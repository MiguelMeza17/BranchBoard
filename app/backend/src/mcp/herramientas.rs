//! Lo que la IA puede hacer. No hay herramientas para borrar definitivamente, borrar progreso, descartar
//! cambios, cambiar roles ni autorizar o rechazar revisiones: no están, así que no se pueden pedir.
//!
//! Todo lo que cambia una tarea deja en ella un comentario automático con el nombre de la IA, para que se
//! sepa qué hizo la persona y qué hizo una IA a su nombre.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use super::unity;
use crate::cm::lectura::rama_actual_workspace;
use crate::comandos::{sprints, tareas as comandos};
use crate::db::tareas::Tarea;
use crate::db::{configuracion, usuarios};
use crate::diff;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::{hoy_local, normalizar_email, EstadoTarea, TipoTarea};
use crate::ramas;
use crate::tareas::{CambiosTarea, DatosNuevaTarea, DatosNuevaTareaConSubtareas};

/// Líneas de un archivo que se mandan a la IA; un asset de Unity puede traer cientos de miles.
const MAX_LINEAS: usize = 1500;
/// Archivos por página en `cambios_de_rama`.
const PAGINA: usize = 60;
/// Archivos que se comparan en una llamada.
const MAX_COMPARADOS: usize = 10;
/// Tareas por grupo en `que_sigue`.
const MAX_GRUPO: usize = 15;

/// Dos agentes a la vez no cambian el proyecto: la carpeta y la rama son una sola.
static ESCRITURA: Mutex<()> = Mutex::new(());

/// Qué le hace al proyecto. El texto es el comentario que deja en la tarea; vacío, ninguno.
enum Efecto {
    Lee,
    Escribe(&'static str),
    Destruye(&'static str),
}

const RASTRO_ELIMINAR: &str = "La mandó a la Papelera";

struct Herramienta {
    nombre: &'static str,
    descripcion: &'static str,
    efecto: Efecto,
    /// `(propiedades, obligatorias)` del JSON Schema.
    datos: fn() -> (Value, &'static [&'static str]),
}

fn texto(descripcion: &str) -> Value {
    json!({ "type": "string", "description": descripcion })
}

fn tipos() -> Value {
    let nombres: Vec<_> = TipoTarea::TODOS
        .iter()
        .filter(|t| **t != TipoTarea::SinDefinir)
        .map(|t| t.como_texto())
        .collect();
    json!({ "type": "string", "enum": nombres })
}

fn datos_tarea() -> Value {
    json!({
        "titulo": texto("Título corto"),
        "detalles": texto("Qué hay que hacer y cuándo se da por terminada"),
        "tipo": tipos(),
        "tarea_padre_id": texto("Solo si es subtarea de otra, ej. T-101"),
        "sprint_id": texto("Id de un sprint (ver listar_sprints)"),
        "backlog_id": texto("Id de un backlog (ver listar_sprints)"),
        "fecha_limite": texto("AAAA-MM-DD"),
    })
}

fn rutas(descripcion: &str) -> Value {
    json!({ "type": "array", "minItems": 1, "items": { "type": "string" }, "description": descripcion })
}

fn solo_id() -> (Value, &'static [&'static str]) {
    (json!({ "id": texto("Id de la tarea, ej. T-101") }), &["id"])
}

const HERRAMIENTAS: &[Herramienta] = &[
    Herramienta {
        nombre: "ver_proyecto",
        descripcion: "Proyecto abierto, quién usa la app y su rol, el equipo y cuántas tareas hay por estado.",
        efecto: Efecto::Lee,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "listar_tareas",
        descripcion: "Tareas del proyecto, resumidas. Sin filtros devuelve todas menos las terminadas.",
        efecto: Efecto::Lee,
        datos: || {
            (
                json!({
                    "estado": { "type": "string", "enum": ["por hacer", "en producción", "en revisión", "terminada"] },
                    "buscar": texto("Texto en el título o los detalles"),
                    "sprint_id": texto("Solo las de este sprint"),
                    "backlog_id": texto("Solo las de este backlog"),
                    "incluir_terminadas": { "type": "boolean" },
                }),
                &[],
            )
        },
    },
    Herramienta {
        nombre: "ver_tarea",
        descripcion: "Una tarea completa: detalles, subtareas, envíos y comentarios.",
        efecto: Efecto::Lee,
        datos: solo_id,
    },
    Herramienta {
        nombre: "listar_sprints",
        descripcion: "Sprints (con_fecha = true) y backlogs (con_fecha = false).",
        efecto: Efecto::Lee,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "ver_avance",
        descripcion: "Avance general (todas las tareas del proyecto), o el de un sprint o backlog.",
        efecto: Efecto::Lee,
        datos: || {
            (
                json!({ "sprint_id": texto("Id del sprint"), "backlog_id": texto("Id del backlog") }),
                &[],
            )
        },
    },
    Herramienta {
        nombre: "cambios_de_rama",
        descripcion: "Archivos que cambió la rama de una tarea, con cuántos hay por extensión, en páginas de 60. No muestra los .meta salvo que se pidan. Con `changeset`, solo los de ese envío.",
        efecto: Efecto::Lee,
        datos: || {
            (
                json!({
                    "id": texto("Id de la tarea"),
                    "changeset": texto("Número del envío, opcional"),
                    "filtro": texto("Solo rutas que contengan este texto, ej. .cs o Scripts/"),
                    "incluir_meta": { "type": "boolean" },
                    "desde": { "type": "integer", "minimum": 0, "description": "El `siguiente` de la página anterior" },
                }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "cambios_de_archivo",
        descripcion: "Diferencias de hasta 10 archivos de la rama de una tarea, línea por línea (+ agregada, - borrada). De una escena o prefab da además qué objetos y componentes cambiaron, aunque sea muy grande.",
        efecto: Efecto::Lee,
        datos: || {
            (
                json!({
                    "id": texto("Id de la tarea"),
                    "rutas": rutas("Rutas tal como las da cambios_de_rama"),
                    "changeset": texto("Número del envío, opcional"),
                }),
                &["id", "rutas"],
            )
        },
    },
    Herramienta {
        nombre: "crear_tarea",
        descripcion: "Crea una tarea individual o una subtarea.",
        efecto: Efecto::Escribe("Creó la tarea"),
        datos: || (datos_tarea(), &["titulo", "tipo"]),
    },
    Herramienta {
        nombre: "crear_subtarea_con_cambios",
        descripcion: "Crea una subtarea con su rama y le pasa TODOS los cambios sin enviar de la tarea padre. Cambia la carpeta del proyecto a la rama nueva, así que úsala solo si la persona pidió mover sus cambios, y pídele antes que guarde la escena en Unity.",
        efecto: Efecto::Escribe("Creó la subtarea y le pasó los cambios sin enviar"),
        datos: || {
            (
                json!({
                    "tarea_padre_id": texto("Tarea que tiene los cambios sin enviar, ej. T-101-1"),
                    "titulo": texto("Título corto"),
                    "detalles": texto("Qué hay que hacer y cuándo se da por terminada"),
                    "tipo": tipos(),
                }),
                &["tarea_padre_id", "titulo", "tipo"],
            )
        },
    },
    Herramienta {
        nombre: "crear_tarea_general",
        descripcion: "Crea una tarea general junto con sus subtareas.",
        efecto: Efecto::Escribe("Creó la tarea con sus subtareas"),
        datos: || {
            let mut datos = datos_tarea();
            datos["subtareas"] = json!({
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "properties": { "titulo": texto("Título corto"), "detalles": texto("Qué hay que hacer"), "tipo": tipos() },
                    "required": ["titulo", "tipo"],
                },
            });
            (datos, &["titulo", "tipo", "subtareas"])
        },
    },
    Herramienta {
        nombre: "editar_tarea",
        descripcion: "Propone un título o detalles nuevos para una tarea por hacer. Queda como edición pendiente hasta que un Líder o Administrador la apruebe.",
        efecto: Efecto::Escribe("Propuso cambios en el título o los detalles"),
        datos: || {
            (
                json!({
                    "id": texto("Id de la tarea"),
                    "titulo": texto("Título nuevo"),
                    "detalles": texto("Detalles nuevos; reemplazan a los anteriores"),
                    "motivo": texto("Por qué se cambia"),
                }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "planificar_tarea",
        descripcion: "Cambia el tipo o la fecha límite de una tarea. Con `fecha_limite` vacía se quita la fecha.",
        efecto: Efecto::Escribe("Cambió el tipo o la fecha límite"),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "tipo": tipos(), "fecha_limite": texto("AAAA-MM-DD, o vacía") }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "asignar_a_sprint",
        descripcion: "Pone una tarea en un sprint; sin `sprint_id` la saca. Solo Líder o Administrador.",
        efecto: Efecto::Escribe("Cambió su sprint"),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "sprint_id": texto("Id del sprint") }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "asignar_a_backlog",
        descripcion: "Pone una tarea en un backlog; sin `backlog_id` la saca. Solo Líder o Administrador.",
        efecto: Efecto::Escribe("Cambió su backlog"),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "backlog_id": texto("Id del backlog") }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "que_sigue",
        descripcion: "Por dónde empezar: lo que la persona tiene en curso, lo rechazado, lo que espera revisión o aprobación, lo atrasado, lo que está en producción sin responsable y lo que está libre para tomar.",
        efecto: Efecto::Lee,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "cambios_sin_enviar",
        descripcion: "Lo que hay ahora en la carpeta del proyecto sin enviar: la rama en la que está, la tarea de esa rama, los archivos cambiados y los nuevos que Unity VC todavía no conoce. Con `rutas` (hasta 10) da también sus diferencias.",
        efecto: Efecto::Lee,
        datos: || (json!({ "rutas": rutas("Rutas tal como las da esta herramienta") }), &[]),
    },
    Herramienta {
        nombre: "errores_de_unity",
        descripcion: "Si el proyecto compila según el registro de Unity de este equipo, y sus errores de compilación.",
        efecto: Efecto::Lee,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "listar_papelera",
        descripcion: "Tareas en la Papelera, con su motivo.",
        efecto: Efecto::Lee,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "comentar_tarea",
        descripcion: "Deja un comentario en una tarea: qué se hizo, qué se probó y qué falta.",
        efecto: Efecto::Escribe(""),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "texto": texto("El comentario, hasta 4000 caracteres") }),
                &["id", "texto"],
            )
        },
    },
    Herramienta {
        nombre: "tomar_tarea",
        descripcion: "Toma una tarea por hacer y sin responsable a nombre de la persona: crea su rama y cambia a ella la carpeta del proyecto. Se niega si hay cambios sin enviar. Pídele antes que guarde la escena en Unity.",
        efecto: Efecto::Escribe("Tomó la tarea"),
        datos: solo_id,
    },
    Herramienta {
        nombre: "ir_a_tarea",
        descripcion: "Cambia la carpeta del proyecto a la rama de una tarea que la persona ya tiene. Se niega si hay cambios sin enviar. Pídele antes que guarde la escena en Unity.",
        efecto: Efecto::Escribe(""),
        datos: solo_id,
    },
    Herramienta {
        nombre: "enviar_cambios",
        descripcion: "Envía a la rama de la tarea los cambios de la carpeta. `archivos` debe nombrar todo lo que da cambios_sin_enviar como cambiado, más los nuevos que quieras agregar; si hay algo que no nombraste no envía nada, para no mandar cambios de otra persona.",
        efecto: Efecto::Escribe("Envió cambios"),
        datos: || {
            (
                json!({
                    "id": texto("Id de la tarea"),
                    "titulo": texto("Qué cambió, corto"),
                    "detalles": texto("Más explicación, opcional"),
                    "archivos": rutas("Rutas tal como las da cambios_sin_enviar"),
                    "tipo": tipos(),
                }),
                &["id", "titulo", "archivos"],
            )
        },
    },
    Herramienta {
        nombre: "enviar_a_revision",
        descripcion: "Manda a revisión una tarea en producción. Se niega si quedan cambios sin enviar o guardados, o si está vacía: su rama necesita al menos un envío propio (traer cambios de dev o de otra tarea no cuenta; lo unido desde sus subtareas sí). Autorizarla lo hace una persona en la app.",
        efecto: Efecto::Escribe("La mandó a revisión"),
        datos: solo_id,
    },
    Herramienta {
        nombre: "asignar_responsable",
        descripcion: "Pone a alguien del equipo a cargo de una tarea y crea su rama si falta; sin `responsable` la deja sin nadie. No cambia la carpeta. Solo Líder o Administrador.",
        efecto: Efecto::Escribe("Cambió el responsable"),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "responsable": texto("Nombre tal como sale en ver_proyecto") }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "mover_tarea",
        descripcion: "Mete una tarea que ya existe, con sus subtareas, dentro de otra. Conserva su número. Solo si está sin asignar o por hacer, y la que la recibe no está en revisión ni terminada.",
        efecto: Efecto::Escribe("La movió dentro de otra tarea"),
        datos: || {
            (
                json!({ "id": texto("Id de la tarea que se mueve"), "dentro_de": texto("Id de la tarea que la recibe") }),
                &["id", "dentro_de"],
            )
        },
    },
    Herramienta {
        nombre: "crear_sprint",
        descripcion: "Crea un sprint que empieza hoy y dura `duracion_dias`; sin duración crea un backlog. Solo Líder o Administrador.",
        efecto: Efecto::Escribe(""),
        datos: || {
            (
                json!({
                    "nombre": texto("Nombre corto"),
                    "descripcion": texto("Objetivo"),
                    "duracion_dias": { "type": "integer", "minimum": 1 },
                }),
                &["nombre"],
            )
        },
    },
    Herramienta {
        nombre: "eliminar_tarea",
        descripcion: "Manda una o varias tareas a la Papelera, solo si la persona lo pidió. Si arrastra subtareas o ya tiene envíos, la primera vez no elimina: dice qué se perdería de vista y hay que repetir con `confirmar` después de que la persona lo acepte. Se recupera con restaurar_tarea.",
        efecto: Efecto::Destruye(RASTRO_ELIMINAR),
        datos: || {
            (
                json!({
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "description": "Ids de las tareas, ej. [\"T-101\"]" },
                    "motivo": texto("Por qué se eliminan"),
                    "confirmar": { "type": "boolean" },
                }),
                &["ids", "motivo"],
            )
        },
    },
    Herramienta {
        nombre: "restaurar_tarea",
        descripcion: "Saca de la Papelera una tarea y las subtareas que se eliminaron con ella. Solo Líder o Administrador.",
        efecto: Efecto::Escribe("La sacó de la Papelera"),
        datos: solo_id,
    },
];

fn buscar(nombre: &str) -> Option<&'static Herramienta> {
    HERRAMIENTAS.iter().find(|h| h.nombre == nombre)
}

pub fn existe(nombre: &str) -> bool {
    buscar(nombre).is_some()
}

pub fn escribe(nombre: &str) -> bool {
    buscar(nombre).is_some_and(|h| !matches!(h.efecto, Efecto::Lee))
}

pub fn lista(solo_lectura: bool) -> Vec<Value> {
    HERRAMIENTAS
        .iter()
        .filter(|h| !solo_lectura || matches!(h.efecto, Efecto::Lee))
        .map(|h| {
            let (mut propiedades, obligatorias) = (h.datos)();
            let lee = matches!(h.efecto, Efecto::Lee);
            if !lee {
                propiedades["agente"] = texto("Tu nombre, ej. Claude; queda en la tarea");
            }
            json!({
                "name": h.nombre,
                "description": h.descripcion,
                "inputSchema": {
                    "type": "object",
                    "properties": propiedades,
                    "required": obligatorias,
                },
                "annotations": {
                    "readOnlyHint": lee,
                    "destructiveHint": matches!(h.efecto, Efecto::Destruye(_)),
                },
            })
        })
        .collect()
}

fn leer<T: DeserializeOwned>(args: Value) -> Resultado<T> {
    serde_json::from_value(args).map_err(|e| Error::Validacion(format!("Datos inválidos: {e}")))
}

/// Un opcional vacío es lo mismo que no mandarlo.
fn opcional(valor: &Option<String>) -> Option<&str> {
    valor.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    id: String,
    tarea_padre_id: String,
    estado: Option<String>,
    buscar: Option<String>,
    sprint_id: Option<String>,
    backlog_id: Option<String>,
    incluir_terminadas: bool,
    changeset: Option<String>,
    filtro: Option<String>,
    incluir_meta: bool,
    desde: usize,
    ids: Vec<String>,
    rutas: Vec<String>,
    archivos: Vec<String>,
    texto: String,
    responsable: Option<String>,
    dentro_de: String,
    nombre: String,
    descripcion: String,
    duracion_dias: Option<u32>,
    confirmar: bool,
    titulo: Option<String>,
    detalles: Option<String>,
    motivo: Option<String>,
    tipo: Option<TipoTarea>,
    fecha_limite: Option<String>,
}

pub fn usar(estado: &AppState, nombre: &str, args: Value) -> Resultado<Value> {
    let h = buscar(nombre).ok_or_else(|| Error::NoEncontrado("la herramienta".into()))?;
    let rastro = match h.efecto {
        Efecto::Lee => return ejecutar(estado, nombre, args, ""),
        Efecto::Escribe(r) | Efecto::Destruye(r) => r,
    };
    let agente = args["agente"]
        .as_str()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or("IA")
        .to_string();
    let _turno = ESCRITURA.lock().unwrap_or_else(|e| e.into_inner());
    let v = ejecutar(estado, nombre, args, &agente)?;
    // La acción ya quedó hecha: que falle el comentario no la convierte en un error.
    let tarea = [&v[0]["id"], &v["tarea"]["id"]]
        .into_iter()
        .find_map(Value::as_str);
    if let (false, Some(id)) = (rastro.is_empty(), tarea) {
        let _ = comandos::comentar_en(estado, id, rastro, Some(&agente));
    }
    Ok(v)
}

fn ejecutar(estado: &AppState, nombre: &str, mut args: Value, agente: &str) -> Resultado<Value> {
    // La fecha basta: `con_fecha` se deduce de ella.
    if nombre.starts_with("crear_tarea") {
        let con_fecha = args["fecha_limite"]
            .as_str()
            .is_some_and(|f| !f.trim().is_empty());
        if let Some(datos) = args.as_object_mut() {
            datos.insert("con_fecha".into(), con_fecha.into());
        }
        let creadas = if nombre == "crear_tarea" {
            vec![comandos::crear_tarea_en(
                estado,
                &leer::<DatosNuevaTarea>(args)?,
            )?]
        } else {
            let datos: DatosNuevaTareaConSubtareas = leer(args)?;
            if datos.subtareas.is_empty() {
                return Err(Error::Validacion(
                    "Una tarea general necesita al menos una subtarea".into(),
                ));
            }
            comandos::crear_tarea_con_subtareas_en(estado, &datos)?
        };
        return resumenes(estado, &creadas);
    }

    let a: Args = leer(args)?;
    match nombre {
        "ver_proyecto" => ver_proyecto(estado),
        "listar_tareas" => {
            let aguja = opcional(&a.buscar).map(str::to_lowercase);
            let filtradas: Vec<_> = comandos::listar_tareas_en(estado)?
                .into_iter()
                .filter(|t| !t.eliminada)
                .filter(|t| match opcional(&a.estado) {
                    Some(e) => t.estado.como_texto() == e,
                    None => a.incluir_terminadas || t.estado.como_texto() != "terminada",
                })
                .filter(|t| {
                    opcional(&a.sprint_id).map_or(true, |s| t.sprint_id.as_deref() == Some(s))
                })
                .filter(|t| {
                    opcional(&a.backlog_id).map_or(true, |b| t.backlog_id.as_deref() == Some(b))
                })
                .filter(|t| {
                    aguja.as_ref().map_or(true, |x| {
                        t.titulo.to_lowercase().contains(x) || t.detalles.to_lowercase().contains(x)
                    })
                })
                .collect();
            resumenes(estado, &filtradas)
        }
        "ver_tarea" => ver_tarea(estado, &a.id),
        "listar_sprints" => {
            let lista: Vec<_> = sprints::listar_sprints_en(estado)?
                .into_iter()
                .map(|s| {
                    json!({
                        "id": s.id, "nombre": s.nombre, "descripcion": s.descripcion,
                        "con_fecha": s.con_fecha, "fecha_inicio": s.fecha_inicio,
                        "fecha_fin": s.fecha_fin, "cerrado": s.cerrado,
                    })
                })
                .collect();
            Ok(json!(lista))
        }
        "ver_avance" => match (opcional(&a.sprint_id), opcional(&a.backlog_id)) {
            (Some(s), _) => a_json(sprints::datos_avance_sprint_en(estado, s)?),
            (None, Some(b)) => a_json(sprints::datos_avance_backlog_en(estado, b)?),
            (None, None) => a_json(sprints::datos_avance_general_en(estado)?),
        },
        "cambios_de_rama" => {
            let d = diff::consultar_en(estado, a.id.trim(), opcional(&a.changeset), None)?;
            Ok(pagina_de_archivos(&d.archivos, &a))
        }
        "cambios_de_archivo" => {
            exigir_pocas(&a.rutas)?;
            if a.rutas.is_empty() {
                return Err(Error::Validacion("Faltan las rutas".into()));
            }
            let d =
                diff::consultar_varios_en(estado, a.id.trim(), opcional(&a.changeset), &a.rutas)?;
            let mut quedan = MAX_LINEAS;
            let archivos: Vec<_> = d
                .archivos
                .iter()
                .map(|f| {
                    let mut v = diferencias(f.lineas.as_deref(), f.aviso.as_deref(), &mut quedan);
                    v["ruta"] = json!(f.ruta);
                    v["estado"] = json!(f.estado);
                    v["binario"] = json!(f.binario);
                    if let Some(r) = &f.resumen {
                        v["objetos"] = json!(r);
                    }
                    v
                })
                .collect();
            Ok(json!({ "archivos": archivos }))
        }
        "que_sigue" => que_sigue(estado),
        "cambios_sin_enviar" => cambios_sin_enviar(estado, &a.rutas),
        "errores_de_unity" => unity::errores(estado),
        "listar_papelera" => {
            let lista: Vec<_> = comandos::listar_papelera_en(estado)?
                .iter()
                .map(|t| {
                    json!({
                        "id": t.id, "titulo": t.titulo, "tarea_padre_id": t.tarea_padre_id,
                        "motivo": t.justificacion_eliminacion, "fecha": t.fecha_eliminacion,
                    })
                })
                .collect();
            Ok(json!(lista))
        }
        "comentar_tarea" => {
            let id = obtener(estado, &a.id)?.id;
            let c = comandos::comentar_en(estado, &id, &a.texto, Some(agente))?;
            Ok(json!({ "tarea_id": c.tarea_id, "comentario": c.texto, "fecha": c.fecha }))
        }
        "tomar_tarea" => {
            let id = obtener(estado, &a.id)?.id;
            comandos::tomar_en(estado, &id)?;
            con_rama(estado, &id)
        }
        "ir_a_tarea" => {
            let t = obtener(estado, &a.id)?;
            let yo = estado.exigir_permiso("cambiar_a_rama_tarea")?;
            if t.asignado_a.as_deref().map(normalizar_email) != Some(normalizar_email(&yo.email)) {
                return Err(Error::Validacion(format!(
                    "{} no está a cargo de la persona que usa la app",
                    t.id
                )));
            }
            comandos::cambiar_a_rama_tarea_en(estado, &t.id)?;
            con_rama(estado, &t.id)
        }
        "enviar_cambios" => enviar_cambios(estado, &a, agente),
        "enviar_a_revision" => {
            let t = obtener(estado, &a.id)?;
            if t.estado != EstadoTarea::EnProduccion {
                return Err(Error::Validacion(format!(
                    "{} no está en producción, está {}",
                    t.id,
                    t.estado.como_texto()
                )));
            }
            if let (Ok(carpeta), Some(rama)) = (estado.workspace_abierto(), &t.rama_asociada) {
                let en_ella = rama_actual_workspace(estado, &carpeta)?
                    .rama
                    .eq_ignore_ascii_case(rama);
                let n = if en_ella {
                    ramas::cambios_pendientes(estado, &carpeta)?.len()
                } else {
                    0
                };
                if n > 0 {
                    return Err(Error::CambiosSinEnviar(n));
                }
            }
            crate::revision::exigir_lista_para_revision(estado, &t.id)?;
            comandos::cambiar_estado_en(estado, &t.id, EstadoTarea::EnRevision)?;
            resumenes(estado, &[obtener(estado, &t.id)?])
        }
        "asignar_responsable" => {
            let t = obtener(estado, &a.id)?;
            match opcional(&a.responsable) {
                Some(nombre) => {
                    let email = correo_de(estado, nombre)?;
                    comandos::asignar_en(estado, &t.id, &email)?;
                }
                None => {
                    comandos::quitar_responsable_en(estado, &t.id)?;
                }
            }
            resumenes(estado, &[obtener(estado, &t.id)?])
        }
        "mover_tarea" => {
            let destino = obtener(estado, &a.dentro_de)?.id;
            comandos::mover_tarea_en(estado, &a.id, &destino)?;
            resumenes(estado, &[obtener(estado, &a.id)?])
        }
        "crear_sprint" => {
            let s = sprints::crear_sprint_en(
                estado,
                &a.nombre,
                &a.descripcion,
                a.duracion_dias.is_some(),
                a.duracion_dias,
            )?;
            Ok(json!({
                "sprint_o_backlog": s.id, "nombre": s.nombre, "con_fecha": s.con_fecha,
                "fecha_inicio": s.fecha_inicio, "fecha_fin": s.fecha_fin,
            }))
        }
        "eliminar_tarea" => eliminar(estado, &a, agente),
        "restaurar_tarea" => {
            let lista = comandos::restaurar_tarea_en(estado, a.id.trim())?;
            resumenes(estado, &lista)
        }
        "crear_subtarea_con_cambios" => {
            let tipo = a
                .tipo
                .ok_or_else(|| Error::Validacion("Falta el tipo de la subtarea".into()))?;
            let (t, archivos) = comandos::crear_subtarea_con_cambios_en(
                estado,
                &a.tarea_padre_id,
                a.titulo.as_deref().unwrap_or_default(),
                a.detalles.as_deref().unwrap_or_default(),
                tipo,
            )?;
            let rama = t.rama_asociada.clone();
            Ok(
                json!({ "tarea": resumenes(estado, &[t])?[0], "rama": rama, "cambios_movidos": archivos }),
            )
        }
        "editar_tarea" => {
            let actual = obtener(estado, &a.id)?;
            if a.titulo.is_none() && a.detalles.is_none() {
                return Err(Error::Validacion("No hay nada que cambiar".into()));
            }
            let r = comandos::proponer_edicion_en(
                estado,
                &actual.id,
                a.titulo.as_deref().unwrap_or(&actual.titulo),
                a.detalles.as_deref().unwrap_or(&actual.detalles),
                opcional(&a.motivo),
            )?;
            resumenes(estado, &[r.tarea])
        }
        "planificar_tarea" => {
            if a.tipo.is_none() && a.fecha_limite.is_none() {
                return Err(Error::Validacion("No hay nada que cambiar".into()));
            }
            let fecha = opcional(&a.fecha_limite).map(str::to_string);
            let cambios = CambiosTarea {
                tipo: a.tipo,
                con_fecha: a.fecha_limite.as_ref().map(|_| fecha.is_some()),
                fecha_limite: a.fecha_limite.as_ref().map(|_| fecha),
                ..Default::default()
            };
            let t = comandos::editar_tarea_en(estado, a.id.trim(), &cambios)?;
            resumenes(estado, &[t])
        }
        "asignar_a_sprint" => {
            let t =
                sprints::asignar_tarea_a_sprint_en(estado, a.id.trim(), opcional(&a.sprint_id))?;
            resumenes(estado, &[t])
        }
        "asignar_a_backlog" => {
            let t =
                sprints::asignar_tarea_a_backlog_en(estado, a.id.trim(), opcional(&a.backlog_id))?;
            resumenes(estado, &[t])
        }
        _ => Err(Error::NoEncontrado("la herramienta".into())),
    }
}

fn exigir_pocas(rutas: &[String]) -> Resultado<()> {
    if rutas.len() > MAX_COMPARADOS {
        return Err(Error::Validacion(format!(
            "Pide como mucho {MAX_COMPARADOS} archivos a la vez"
        )));
    }
    Ok(())
}

fn diferencias(
    lineas: Option<&[diff::LineaDiff]>,
    aviso: Option<&str>,
    quedan: &mut usize,
) -> Value {
    let (texto, recortado) = lineas_cercanas(lineas.unwrap_or_default(), *quedan);
    *quedan = quedan.saturating_sub(texto.lines().count());
    json!({ "aviso": aviso, "diferencias": texto, "recortado": recortado })
}

fn extension(ruta: &str) -> String {
    let nombre = ruta.rsplit('/').next().unwrap_or_default();
    match nombre.rsplit_once('.') {
        Some((_, e)) => format!(".{}", e.to_lowercase()),
        None => "(sin extensión)".into(),
    }
}

fn pagina_de_archivos(todos: &[diff::ArchivoDiff], a: &Args) -> Value {
    let filtro = opcional(&a.filtro).map(str::to_lowercase);
    let (metas, archivos): (Vec<_>, Vec<_>) = todos
        .iter()
        .filter(|f| {
            filtro
                .as_ref()
                .map_or(true, |x| f.ruta.to_lowercase().contains(x))
        })
        .partition(|f| !a.incluir_meta && extension(&f.ruta) == ".meta");
    let mut por_extension: BTreeMap<String, usize> = BTreeMap::new();
    for f in &archivos {
        *por_extension.entry(extension(&f.ruta)).or_default() += 1;
    }
    let pagina: Vec<_> = archivos
        .iter()
        .skip(a.desde)
        .take(PAGINA)
        .map(|f| {
            let mut v = json!({ "ruta": f.ruta, "estado": f.estado });
            if let Some(r) = &f.ruta_anterior {
                v["ruta_anterior"] = json!(r);
            }
            if f.binario {
                v["binario"] = json!(true);
            }
            v
        })
        .collect();
    let fin = a.desde.saturating_add(pagina.len());
    json!({
        "total": archivos.len(),
        "por_extension": por_extension,
        "meta_ocultos": metas.len(),
        "archivos": pagina,
        "siguiente": (fin < archivos.len()).then_some(fin),
    })
}

fn con_rama(estado: &AppState, id: &str) -> Resultado<Value> {
    let t = obtener(estado, id)?;
    let rama = t.rama_asociada.clone();
    Ok(json!({ "tarea": resumenes(estado, &[t])?[0], "rama": rama }))
}

/// El correo de alguien del equipo por su nombre completo o, si no se repite, por una parte de él.
fn correo_de(estado: &AppState, nombre: &str) -> Resultado<String> {
    let buscado = nombre.trim().to_lowercase();
    let equipo: Vec<(String, String)> = estado
        .con_db(|db| usuarios::listar(db.conexion()))?
        .into_iter()
        .map(|u| {
            let completo = format!("{} {}", u.nombre, u.apellido);
            (completo.trim().to_lowercase(), u.email)
        })
        .collect();
    let exactos: Vec<_> = equipo.iter().filter(|(n, _)| *n == buscado).collect();
    let hallados = if exactos.is_empty() {
        equipo
            .iter()
            .filter(|(n, _)| n.contains(&buscado))
            .collect()
    } else {
        exactos
    };
    match hallados.as_slice() {
        [(_, email)] => Ok(email.clone()),
        [] => Err(Error::NoEncontrado(format!("{nombre} en el equipo"))),
        _ => Err(Error::Validacion(format!(
            "Hay más de una persona que coincide con {nombre}: usa el nombre completo"
        ))),
    }
}

fn que_sigue(estado: &AppState) -> Resultado<Value> {
    let yo = normalizar_email(&estado.exigir_permiso("listar_tareas")?.email);
    let todas = comandos::listar_tareas_en(estado)?;
    let nombres = Nombres::cargar(estado)?;
    let hoy = hoy_local();
    let general = |t: &Tarea| {
        todas
            .iter()
            .any(|h| h.tarea_padre_id.as_deref() == Some(&t.id) && !h.eliminada)
    };
    let grupo = |cumple: &dyn Fn(&Tarea) -> bool| {
        let lista: Vec<_> = todas
            .iter()
            .filter(|t| !t.eliminada && t.estado != EstadoTarea::Terminada && cumple(t))
            .collect();
        let tareas: Vec<_> = lista
            .iter()
            .take(MAX_GRUPO)
            .map(|t| {
                json!({
                    "id": t.id, "titulo": t.titulo, "tipo": t.tipo, "estado": t.estado,
                    "asignado_a": t.asignado_a.as_deref().map(|e| nombres.de(e)),
                    "fecha_limite": t.fecha_limite, "motivo_rechazo": t.motivo_rechazo,
                })
            })
            .collect();
        json!({ "total": lista.len(), "tareas": tareas })
    };
    let mia = |t: &Tarea| t.asignado_a.as_deref().map(normalizar_email) == Some(yo.clone());
    Ok(json!({
        "en_curso": grupo(&|t| mia(t) && t.estado == EstadoTarea::EnProduccion && !general(t)),
        "rechazadas": grupo(&|t| t.motivo_rechazo.is_some() && t.estado == EstadoTarea::EnProduccion),
        "esperan_revision": grupo(&|t| t.estado == EstadoTarea::EnRevision),
        "esperan_aprobacion": grupo(&|t| t.pendiente_aprobacion || t.edicion_pendiente),
        "atrasadas": grupo(&|t| t.fecha_limite.as_deref().is_some_and(|f| f < hoy.as_str())),
        "en_produccion_sin_responsable": grupo(&|t| {
            t.estado == EstadoTarea::EnProduccion && t.asignado_a.is_none() && !general(t)
        }),
        "libres": grupo(&|t| {
            t.estado == EstadoTarea::PorHacer
                && t.asignado_a.is_none()
                && !t.pendiente_aprobacion
                && !general(t)
        }),
    }))
}

fn cambios_sin_enviar(estado: &AppState, rutas: &[String]) -> Resultado<Value> {
    exigir_pocas(rutas)?;
    let carpeta = estado.workspace_abierto()?;
    let p = comandos::cambios_pendientes_en(estado, None)?;
    let nuevos = unity::sin_agregar(estado, &carpeta)?;
    let tarea = comandos::listar_tareas_en(estado)?
        .into_iter()
        .find(|t| {
            !t.eliminada
                && t.rama_asociada
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(&p.rama_actual))
        })
        .map(|t| t.id);
    let mut quedan = MAX_LINEAS;
    let mut comparados = Vec::new();
    for ruta in rutas {
        // Solo lo que cambió: no sirve para leer cualquier archivo del equipo.
        let cambiado = p.archivos_detallados.iter().find(|f| f.ruta == *ruta);
        // Uno agregado (`AD`) no existe todavía en la rama.
        let anterior = match cambiado {
            Some(f) if f.estado.contains("AD") || f.estado.contains("CP") => None,
            Some(f) => Some(f.ruta_anterior.as_deref().unwrap_or(&f.ruta)),
            None if nuevos.contains(ruta) => None,
            None => {
                return Err(Error::Validacion(format!(
                    "{ruta} no tiene cambios sin enviar"
                )))
            }
        };
        let (lineas, aviso) = match unity::comparar_pendiente(estado, &carpeta, ruta, anterior)? {
            Ok(l) => (Some(l), None),
            Err(motivo) => (None, Some(motivo)),
        };
        let mut v = diferencias(lineas.as_deref(), aviso.as_deref(), &mut quedan);
        v["ruta"] = json!(ruta);
        comparados.push(v);
    }
    let mut v = json!({
        "rama": p.rama_actual,
        "tarea": tarea,
        "cambiados": p.archivos_detallados,
        "nuevos_sin_agregar": nuevos,
    });
    if !comparados.is_empty() {
        v["comparados"] = json!(comparados);
    }
    Ok(v)
}

/// Qué archivos hay que agregar antes de enviar, o por qué no se envía. Un archivo nuevo va con las
/// carpetas nuevas que lo contienen y con sus `.meta`: sin ellos Unity pierde las referencias.
fn planear_envio(
    pedidos: &[String],
    cambiados: &[String],
    nuevos: &[String],
) -> Resultado<Vec<String>> {
    let limpiar = |r: &String| r.trim().replace('\\', "/").trim_matches('/').to_string();
    let pedidos: Vec<String> = pedidos.iter().map(limpiar).collect();
    let sin_nombrar: Vec<&str> = cambiados
        .iter()
        .filter(|c| !pedidos.contains(c))
        .map(String::as_str)
        .collect();
    if !sin_nombrar.is_empty() {
        return Err(Error::Validacion(format!(
            "No se envió nada: en la carpeta hay cambios que no nombraste ({}). Un envío los lleva todos: si no son tuyos, pregúntale a la persona",
            sin_nombrar.join(", ")
        )));
    }
    if let Some(r) = pedidos
        .iter()
        .find(|r| !cambiados.contains(r) && !nuevos.contains(r))
    {
        return Err(Error::Validacion(format!(
            "No se envió nada: {r} no tiene cambios sin enviar"
        )));
    }
    let mut agregar: Vec<String> = Vec::new();
    for r in pedidos.iter().filter(|r| nuevos.contains(r)) {
        for n in nuevos {
            let base = n.strip_suffix(".meta").unwrap_or(n);
            if (r == base || r.starts_with(&format!("{base}/"))) && !agregar.contains(n) {
                agregar.push(n.clone());
            }
        }
        if !agregar.contains(r) {
            agregar.push(r.clone());
        }
    }
    Ok(agregar)
}

fn enviar_cambios(estado: &AppState, a: &Args, agente: &str) -> Resultado<Value> {
    let yo = estado.exigir_permiso("hacer_checkin")?;
    let t = obtener(estado, &a.id)?;
    let rama = t
        .rama_asociada
        .clone()
        .ok_or_else(|| Error::Validacion(format!("{} todavía no tiene rama", t.id)))?;
    let tipo = a.tipo.unwrap_or(t.tipo);
    let detalles = format!(
        "{}\n\nEnviado por {agente} (IA)",
        a.detalles.as_deref().unwrap_or_default().trim()
    );
    // Todo lo que puede fallar se revisa antes de agregar archivos.
    estado.con_db(|db| crate::tareas::tarea_para_checkin(db.conexion(), &yo.email, &rama))?;
    let titulo = a.titulo.as_deref().unwrap_or_default();
    crate::tareas::armar_comentario_checkin(titulo, &detalles, tipo)?;
    let carpeta = estado.workspace_abierto()?;
    let actual = rama_actual_workspace(estado, &carpeta)?.rama;
    if !actual.eq_ignore_ascii_case(&rama) {
        return Err(Error::Validacion(format!(
            "La carpeta del proyecto está en {actual}, no en la rama de {}",
            t.id
        )));
    }
    let agregar = planear_envio(
        &a.archivos,
        &ramas::cambios_pendientes(estado, &carpeta)?,
        &unity::sin_agregar(estado, &carpeta)?,
    )?;
    unity::agregar(estado, &carpeta, &agregar)?;
    let envio = comandos::hacer_checkin_en(estado, &rama, titulo, detalles.trim(), tipo)?;
    Ok(json!({
        "tarea": resumenes(estado, &[obtener(estado, &t.id)?])?[0],
        "changeset": envio.hash,
        "agregados": agregar,
    }))
}

fn eliminar(estado: &AppState, a: &Args, agente: &str) -> Resultado<Value> {
    estado.exigir_permiso("eliminar_tarea")?;
    let motivo = opcional(&a.motivo).ok_or_else(|| Error::Validacion("Falta el motivo".into()))?;
    if a.ids.is_empty() {
        return Err(Error::Validacion("Falta decir qué tareas eliminar".into()));
    }
    // Todo se comprueba antes de eliminar la primera. Una subtarea que ya arrastra otra pedida no se repite.
    let mut raices: Vec<String> = Vec::new();
    let mut afectadas: Vec<Tarea> = Vec::new();
    for id in &a.ids {
        let t = obtener(estado, id)?;
        if afectadas.iter().any(|x| x.id == t.id) {
            continue;
        }
        let suyas =
            estado.con_db(|db| crate::tareas::afectadas_al_eliminar(db.conexion(), &t.id))?;
        raices.retain(|r| !suyas.iter().any(|x| x.id == *r));
        afectadas.retain(|r| !suyas.iter().any(|x| x.id == r.id));
        raices.push(t.id);
        afectadas.extend(suyas);
    }
    let mut envios = 0;
    for x in &afectadas {
        envios += comandos::listar_commits_en(estado, Some(&x.id))?.len();
    }
    let arrastra = afectadas
        .iter()
        .any(|x| !a.ids.iter().any(|id| id.trim() == x.id));
    if !a.confirmar && (arrastra || envios > 0) {
        let lista: Vec<_> = afectadas
            .iter()
            .map(|x| format!("{} {}", x.id, x.titulo))
            .collect();
        return Err(Error::Validacion(format!(
            "No se eliminó nada. Irían a la Papelera: {}. Tienen {envios} envíos. Muéstraselo a la persona y, si acepta, repite con confirmar = true",
            lista.join("; ")
        )));
    }
    let motivo = format!("{motivo} ({agente}, por IA)");
    let mut eliminadas = Vec::new();
    for (i, id) in raices.iter().enumerate() {
        match comandos::eliminar_tarea_en(estado, id, &motivo) {
            Ok(lista) => eliminadas.extend(lista),
            Err(e) if i > 0 => {
                return Err(Error::Validacion(format!(
                    "{id} no se eliminó: {e}. Ya están en la Papelera: {}",
                    raices[..i].join(", ")
                )))
            }
            Err(e) => return Err(e),
        }
        // El rastro de la primera lo deja `usar`.
        if i > 0 {
            let _ = comandos::comentar_en(estado, id, RASTRO_ELIMINAR, Some(agente));
        }
    }
    resumenes(estado, &eliminadas)
}

fn a_json(valor: impl serde::Serialize) -> Resultado<Value> {
    serde_json::to_value(valor).map_err(|e| Error::Interno(e.to_string()))
}

fn obtener(estado: &AppState, id: &str) -> Resultado<Tarea> {
    let id = id.trim();
    comandos::listar_tareas_en(estado)?
        .into_iter()
        .find(|t| t.id == id && !t.eliminada)
        .ok_or_else(|| Error::NoEncontrado(format!("la tarea {id}")))
}

/// Correo → nombre. A la IA no se le mandan correos.
struct Nombres(HashMap<String, String>);

impl Nombres {
    fn cargar(estado: &AppState) -> Resultado<Self> {
        let lista = estado.con_db(|db| usuarios::listar(db.conexion()))?;
        Ok(Self(
            lista
                .into_iter()
                .map(|u| {
                    let nombre = format!("{} {}", u.nombre, u.apellido).trim().to_string();
                    (normalizar_email(&u.email), nombre)
                })
                .collect(),
        ))
    }

    fn de(&self, email: &str) -> String {
        self.0
            .get(&normalizar_email(email))
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| "Alguien fuera del equipo".into())
    }
}

fn resumen(t: &Tarea, nombres: &Nombres, todas: &[Tarea]) -> Value {
    json!({
        "id": t.id,
        "titulo": t.titulo,
        "tipo": t.tipo,
        "estado": t.estado,
        "general": todas.iter().any(|h| h.tarea_padre_id.as_deref() == Some(&t.id) && !h.eliminada),
        "tarea_padre_id": t.tarea_padre_id,
        "asignado_a": t.asignado_a.as_deref().map(|e| nombres.de(e)),
        "sprint_id": t.sprint_id,
        "backlog_id": t.backlog_id,
        "fecha_limite": t.fecha_limite,
        "pendiente_aprobacion": t.pendiente_aprobacion,
        "edicion_pendiente": t.edicion_pendiente,
    })
}

fn resumenes(estado: &AppState, tareas: &[Tarea]) -> Resultado<Value> {
    let nombres = Nombres::cargar(estado)?;
    let todas = comandos::listar_tareas_en(estado)?;
    Ok(tareas
        .iter()
        .map(|t| resumen(t, &nombres, &todas))
        .collect())
}

fn ver_proyecto(estado: &AppState) -> Resultado<Value> {
    let yo = estado.exigir_permiso("listar_tareas")?;
    let tareas = comandos::listar_tareas_en(estado)?;
    let mut por_estado: HashMap<&str, usize> = HashMap::new();
    for t in tareas.iter().filter(|t| !t.eliminada) {
        *por_estado.entry(t.estado.como_texto()).or_default() += 1;
    }
    let nombres = Nombres::cargar(estado)?;
    let (proyecto, equipo) = estado.con_db(|db| {
        Ok((
            configuracion::leer(db.conexion(), "nombre_proyecto")?,
            usuarios::listar(db.conexion())?,
        ))
    })?;
    let equipo: Vec<_> = equipo
        .iter()
        .map(|u| json!({ "nombre": nombres.de(&u.email), "rol": u.rol }))
        .collect();
    Ok(json!({
        "proyecto": proyecto,
        "usuario": nombres.de(&yo.email),
        "rol": yo.rol,
        "equipo": equipo,
        "tareas_por_estado": por_estado,
    }))
}

fn ver_tarea(estado: &AppState, id: &str) -> Resultado<Value> {
    let t = obtener(estado, id)?;
    let todas = comandos::listar_tareas_en(estado)?;
    let nombres = Nombres::cargar(estado)?;
    let checkins: Vec<_> = comandos::listar_commits_en(estado, Some(&t.id))?
        .iter()
        .map(|c| {
            json!({
                "changeset": c.hash, "mensaje": c.mensaje, "descripcion": c.descripcion,
                "autor": nombres.de(&c.autor), "fecha": c.fecha,
            })
        })
        .collect();
    let subtareas: Vec<_> = todas
        .iter()
        .filter(|h| h.tarea_padre_id.as_deref() == Some(&t.id) && !h.eliminada)
        .map(|h| resumen(h, &nombres, &todas))
        .collect();
    let mut v = resumen(&t, &nombres, &todas);
    v["detalles"] = json!(t.detalles);
    v["creada_por"] = json!(nombres.de(&t.creado_por));
    v["fecha_creacion"] = json!(t.fecha_creacion);
    v["rama"] = json!(t.rama_asociada);
    v["motivo_rechazo"] = json!(t.motivo_rechazo);
    v["subtareas"] = json!(subtareas);
    v["checkins"] = json!(checkins);
    let comentarios: Vec<_> = comandos::listar_comentarios_en(estado, &t.id)?
        .iter()
        .map(|c| json!({ "autor": nombres.de(&c.autor), "ia": c.ia, "fecha": c.fecha, "texto": c.texto }))
        .collect();
    v["comentarios"] = json!(comentarios);
    Ok(v)
}

/// Las líneas cambiadas con 3 de contexto, como en un diff normal. El segundo valor dice si se cortó.
fn lineas_cercanas(lineas: &[diff::LineaDiff], max: usize) -> (String, bool) {
    const CONTEXTO: usize = 3;
    let mut cerca = vec![false; lineas.len()];
    for (i, _) in lineas.iter().enumerate().filter(|(_, l)| l.tipo != "igual") {
        let fin = (i + CONTEXTO + 1).min(lineas.len());
        cerca[i.saturating_sub(CONTEXTO)..fin].fill(true);
    }
    let (mut salida, mut puestas, mut anterior) = (String::new(), 0, None);
    for (i, l) in lineas.iter().enumerate().filter(|(i, _)| cerca[*i]) {
        if puestas == max {
            return (salida, true);
        }
        if anterior.map_or(i > 0, |a: usize| a + 1 != i) {
            let n = l.nueva.or(l.anterior).unwrap_or_default();
            salida.push_str(&format!("@@ línea {n} @@\n"));
        }
        let signo = match l.tipo.as_str() {
            "agregada" => '+',
            "borrada" => '-',
            _ => ' ',
        };
        salida.push(signo);
        salida.push_str(l.texto.trim_end_matches(['\r', '\n']));
        salida.push('\n');
        anterior = Some(i);
        puestas += 1;
    }
    (salida, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::usuarios::Usuario;
    use crate::db::Db;
    use crate::mcp::protocolo::responder;
    use crate::modelo::Rol;

    const ADMIN: &str = "admin@virustf.dev";
    const DEV: &str = "dev@virustf.dev";

    fn proyecto(yo: &str) -> AppState {
        let db = Db::en_memoria().unwrap();
        for (email, nombre, rol) in [
            (ADMIN, "Ana", Rol::Administrador),
            (DEV, "Dani", Rol::Desarrollador),
        ] {
            usuarios::insertar(
                db.conexion(),
                &Usuario {
                    email: email.into(),
                    nombre: nombre.into(),
                    apellido: "Prueba".into(),
                    rol,
                    fecha_alta: "2026-12-23".into(),
                },
            )
            .unwrap();
        }
        let estado = AppState::default();
        estado.abrir_proyecto(db);
        estado.fijar_usuario(Some(yo));
        estado
    }

    /// `(resultado, falló, cambió algo)` de una herramienta, pasando por el protocolo.
    fn llamar(estado: &AppState, nombre: &str, args: Value) -> (String, bool, bool) {
        let m = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": nombre, "arguments": args } });
        let r = responder(estado, &m.to_string());
        let v: Value = serde_json::from_str(&r.texto.unwrap()).unwrap();
        (
            v["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string(),
            v["result"]["isError"].as_bool().unwrap(),
            r.cambio,
        )
    }

    fn bien(estado: &AppState, nombre: &str, args: Value) -> Value {
        let (texto, fallo, _) = llamar(estado, nombre, args);
        assert!(!fallo, "{nombre}: {texto}");
        serde_json::from_str(&texto).unwrap()
    }

    #[test]
    fn crea_lee_y_edita_sin_mostrar_correos() {
        let e = proyecto(ADMIN);
        let general = bien(
            &e,
            "crear_tarea_general",
            json!({ "titulo": "Etapas", "tipo": "Scripting", "subtareas": [{ "titulo": "Etapa 1", "tipo": "Scripting" }] }),
        );
        assert_eq!(general[0]["general"], true);
        let id = general[0]["id"].as_str().unwrap();
        let sub = general[1]["id"].as_str().unwrap();
        assert_eq!(general[1]["tarea_padre_id"], id);

        let (_, _, cambio) = llamar(&e, "listar_tareas", json!({}));
        assert!(!cambio);
        let (_, fallo, cambio) = llamar(
            &e,
            "crear_tarea",
            json!({ "titulo": "Puerta", "tipo": "Audio", "fecha_limite": "2027-01-15" }),
        );
        assert!(!fallo && cambio);
        let puerta = bien(&e, "listar_tareas", json!({ "buscar": "PUERTA" }));
        assert_eq!(puerta.as_array().unwrap().len(), 1);
        assert_eq!(puerta[0]["fecha_limite"], "2027-01-15");
        let puerta_id = puerta[0]["id"].clone();
        let sin = bien(
            &e,
            "planificar_tarea",
            json!({ "id": puerta_id, "fecha_limite": "" }),
        );
        assert_eq!(sin[0]["fecha_limite"], Value::Null);
        assert_eq!(sin[0]["tipo"], "Audio");

        let editada = bien(
            &e,
            "editar_tarea",
            json!({ "id": sub, "detalles": "Con prueba" }),
        );
        assert_eq!(editada[0]["edicion_pendiente"], true);
        let t = bien(&e, "ver_tarea", json!({ "id": sub }));
        assert_eq!(t["detalles"], "Con prueba");
        assert_eq!(t["creada_por"], "Ana Prueba");
        for (h, args) in [
            ("ver_proyecto", json!({})),
            ("listar_tareas", json!({})),
            ("ver_tarea", json!({ "id": id })),
        ] {
            assert!(
                !llamar(&e, h, args).0.contains('@'),
                "{h} muestra un correo"
            );
        }
    }

    #[test]
    fn respeta_el_rol_y_no_ofrece_lo_que_decide_una_persona() {
        let e = proyecto(DEV);
        let t = bien(
            &e,
            "crear_tarea",
            json!({ "titulo": "Mía", "tipo": "Scripting" }),
        );
        assert_eq!(t[0]["pendiente_aprobacion"], true);
        let (texto, fallo, cambio) = llamar(
            &e,
            "asignar_a_sprint",
            json!({ "id": t[0]["id"], "sprint_id": "S-1" }),
        );
        assert!(fallo && !cambio);
        assert_eq!(texto, Error::SinPermiso.to_string());

        for prohibida in [
            "eliminar_definitivamente",
            "autorizar_merge",
            "rechazar_revision",
            "borrar_progreso",
            "descartar_pendientes",
            "cambiar_rol",
        ] {
            assert!(!existe(prohibida));
        }
        let m = json!({ "id": 1, "method": "tools/call", "params": { "name": "autorizar_merge" } });
        assert!(responder(&e, &m.to_string())
            .texto
            .unwrap()
            .contains("-32602"));
    }

    #[test]
    fn subtarea_con_cambios_que_falla_no_deja_nada() {
        let e = proyecto(ADMIN);
        let t = bien(
            &e,
            "crear_tarea",
            json!({ "titulo": "Etapa 1", "tipo": "Scripting" }),
        );
        let id = &t[0]["id"];
        for args in [
            json!({ "tarea_padre_id": id, "titulo": "Luz" }),
            json!({ "tarea_padre_id": id, "titulo": " ", "tipo": "Scripting" }),
            json!({ "tarea_padre_id": id, "titulo": "Luz", "tipo": "Scripting" }),
        ] {
            let (texto, fallo, cambio) = llamar(&e, "crear_subtarea_con_cambios", args);
            assert!(fallo && !cambio, "{texto}");
        }
        let todas = bien(&e, "listar_tareas", json!({}));
        assert_eq!(todas.as_array().unwrap().len(), 1);
    }

    #[test]
    fn protocolo_basico_y_sin_proyecto() {
        let e = AppState::default();
        let pedir = |m: Value| responder(&e, &m.to_string()).texto;
        let r = pedir(json!({ "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }))
            .unwrap();
        assert!(r.contains("\"protocolVersion\":\"2025-03-26\""));
        assert!(pedir(json!({ "method": "notifications/initialized" })).is_none());
        let lista: Value =
            serde_json::from_str(&pedir(json!({ "id": 1, "method": "tools/list" })).unwrap())
                .unwrap();
        assert_eq!(
            lista["result"]["tools"].as_array().unwrap().len(),
            HERRAMIENTAS.len()
        );
        assert!(responder(&e, "no es json")
            .texto
            .unwrap()
            .contains("-32700"));
        let (_, fallo, _) = llamar(&e, "listar_tareas", json!({}));
        assert!(fallo);
    }

    #[test]
    fn eliminar_avisa_antes_y_restaurar_devuelve_lo_mismo() {
        let e = proyecto(ADMIN);
        let g = bien(
            &e,
            "crear_tarea_general",
            json!({ "titulo": "Etapas", "tipo": "Scripting", "agente": "Claude",
                "subtareas": [{ "titulo": "Una", "tipo": "Audio" }, { "titulo": "Dos", "tipo": "Audio" }] }),
        );
        let (padre, una, dos) = (&g[0]["id"], &g[1]["id"], &g[2]["id"]);
        // Una ya estaba en la Papelera por su cuenta: no vuelve con las demás.
        bien(
            &e,
            "eliminar_tarea",
            json!({ "ids": [una], "motivo": "Repetida" }),
        );
        std::thread::sleep(std::time::Duration::from_millis(5));

        let (_, fallo, _) = llamar(&e, "eliminar_tarea", json!({ "ids": [padre] }));
        assert!(fallo, "sin motivo");
        let pedido = json!({ "ids": [padre], "motivo": "Prueba" });
        let (texto, fallo, cambio) = llamar(&e, "eliminar_tarea", pedido);
        assert!(
            fallo && !cambio && texto.contains(dos.as_str().unwrap()),
            "{texto}"
        );
        let pedido = json!({ "ids": [padre], "motivo": "Prueba", "confirmar": true });
        assert_eq!(
            bien(&e, "eliminar_tarea", pedido).as_array().unwrap().len(),
            2
        );
        assert_eq!(bien(&e, "listar_tareas", json!({})), json!([]));
        let papelera = bien(&e, "listar_papelera", json!({}));
        assert_eq!(papelera.as_array().unwrap().len(), 3);

        let (_, fallo, _) = llamar(&e, "restaurar_tarea", json!({ "id": dos }));
        assert!(fallo, "su padre sigue en la Papelera");
        let vuelven = bien(&e, "restaurar_tarea", json!({ "id": padre }));
        assert_eq!(vuelven.as_array().unwrap().len(), 2);
        assert_eq!(bien(&e, "listar_papelera", json!({}))[0]["id"], *una);
        assert!(llamar(&e, "restaurar_tarea", json!({ "id": padre })).1);

        let t = bien(&e, "ver_tarea", json!({ "id": padre }));
        let textos: Vec<_> = t["comentarios"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["ia"].as_str().unwrap(), c["texto"].as_str().unwrap()))
            .collect();
        assert_eq!(textos[0], ("Claude", "Creó la tarea con sus subtareas"));
        assert_eq!(textos[2], ("IA", "La sacó de la Papelera"));

        e.fijar_usuario(Some(DEV));
        for h in ["eliminar_tarea", "restaurar_tarea"] {
            let pedido = json!({ "id": dos, "ids": [dos], "motivo": "x", "confirmar": true });
            assert!(llamar(&e, h, pedido).1, "{h}");
        }
    }

    #[test]
    fn eliminar_varias_de_una_vez() {
        let e = proyecto(ADMIN);
        let crear = |titulo: &str| {
            bien(
                &e,
                "crear_tarea",
                json!({ "titulo": titulo, "tipo": "Audio" }),
            )[0]["id"]
                .clone()
        };
        let (a, b, c) = (crear("Uno"), crear("Dos"), crear("Tres"));
        assert!(llamar(&e, "eliminar_tarea", json!({ "ids": [], "motivo": "x" })).1);
        // Si una no existe, no se elimina ninguna.
        let mal = json!({ "ids": [a, "T-999"], "motivo": "x" });
        assert!(llamar(&e, "eliminar_tarea", mal).1);
        assert_eq!(
            bien(&e, "listar_tareas", json!({}))
                .as_array()
                .unwrap()
                .len(),
            3
        );
        // Repetidas en la lista cuentan una vez; sin subtareas ni envíos no pide confirmar.
        let v = bien(
            &e,
            "eliminar_tarea",
            json!({ "ids": [a, b, a], "motivo": "Repetidas", "agente": "Claude" }),
        );
        assert_eq!(v.as_array().unwrap().len(), 2);
        let quedan = bien(&e, "listar_tareas", json!({}));
        assert_eq!(
            (quedan.as_array().unwrap().len(), &quedan[0]["id"]),
            (1, &c)
        );
        bien(&e, "restaurar_tarea", json!({ "id": b }));
        let t = bien(&e, "ver_tarea", json!({ "id": b }));
        assert!(
            t["comentarios"].to_string().contains(RASTRO_ELIMINAR),
            "{t}"
        );

        // Pedir la general y su subtarea juntas es una sola eliminación.
        let g = bien(
            &e,
            "crear_tarea_general",
            json!({ "titulo": "G", "tipo": "Scripting", "subtareas": [{ "titulo": "S", "tipo": "Audio" }] }),
        );
        let v = bien(
            &e,
            "eliminar_tarea",
            json!({ "ids": [g[1]["id"], g[0]["id"]], "motivo": "x" }),
        );
        assert_eq!(v.as_array().unwrap().len(), 2);
        let vuelven = bien(&e, "restaurar_tarea", json!({ "id": g[0]["id"] }));
        assert_eq!(vuelven.as_array().unwrap().len(), 2);
    }

    #[test]
    fn en_solo_lectura_no_cambia_nada() {
        let e = proyecto(ADMIN);
        let pedir = |m: Value| {
            let r = crate::mcp::protocolo::responder_en(&e, &m.to_string(), true);
            (
                serde_json::from_str::<Value>(&r.texto.unwrap()).unwrap(),
                r.cambio,
            )
        };
        let (lista, _) = pedir(json!({ "id": 1, "method": "tools/list" }));
        let ofrecidas = lista["result"]["tools"].as_array().unwrap();
        assert!(ofrecidas
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true));
        for h in HERRAMIENTAS {
            let lee = matches!(h.efecto, Efecto::Lee);
            assert_eq!(ofrecidas.iter().any(|t| t["name"] == h.nombre), lee);
        }
        let (r, cambio) = pedir(json!({ "id": 1, "method": "tools/call",
            "params": { "name": "crear_tarea", "arguments": { "titulo": "x", "tipo": "Audio" } } }));
        assert!(r["result"]["isError"] == true && !cambio);
        assert_eq!(bien(&e, "listar_tareas", json!({})), json!([]));
    }

    #[test]
    fn planifica_comenta_y_dice_que_sigue() {
        let e = proyecto(ADMIN);
        let s = bien(
            &e,
            "crear_sprint",
            json!({ "nombre": "Uno", "duracion_dias": 7 }),
        );
        assert_eq!(s["con_fecha"], true);
        let b = bien(&e, "crear_sprint", json!({ "nombre": "Ideas" }));
        assert_eq!(b["con_fecha"], false);
        let t = bien(
            &e,
            "crear_tarea",
            json!({ "titulo": "Luz", "tipo": "Audio", "fecha_limite": "2020-01-01" }),
        );
        let id = &t[0]["id"];
        let sprint = &s["sprint_o_backlog"];
        bien(
            &e,
            "asignar_a_sprint",
            json!({ "id": id, "sprint_id": sprint }),
        );
        bien(
            &e,
            "comentar_tarea",
            json!({ "id": id, "texto": "Falta probar" }),
        );
        let que = bien(&e, "que_sigue", json!({}));
        assert_eq!(que["libres"]["total"], 1);
        assert_eq!(que["atrasadas"]["tareas"][0]["id"], *id);
        assert_eq!(que["en_curso"]["total"], 0);

        assert_eq!(correo_de(&e, "dani").unwrap(), DEV);
        assert_eq!(correo_de(&e, "Ana Prueba").unwrap(), ADMIN);
        assert!(correo_de(&e, "Prueba").is_err(), "hay dos");
        assert!(correo_de(&e, "Nadie").is_err());

        // Sin carpeta del proyecto no se toma, envía ni compara nada.
        for (h, args) in [
            ("tomar_tarea", json!({ "id": id })),
            ("ir_a_tarea", json!({ "id": id })),
            ("enviar_a_revision", json!({ "id": id })),
            ("cambios_sin_enviar", json!({})),
            (
                "enviar_cambios",
                json!({ "id": id, "titulo": "x", "archivos": ["a"] }),
            ),
        ] {
            assert!(llamar(&e, h, args).1, "{h}");
        }
    }

    #[test]
    fn el_envio_no_lleva_lo_que_no_se_nombro() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let cambiados = l(&["Assets/Escena.unity"]);
        let nuevos = l(&[
            "Assets/IA",
            "Assets/IA.meta",
            "Assets/IA/A.cs",
            "Assets/IA/A.cs.meta",
            "nota.txt",
        ]);
        let e = planear_envio(&l(&["Assets/IA/A.cs"]), &cambiados, &nuevos).unwrap_err();
        assert!(e.to_string().contains("Assets/Escena.unity"));
        assert!(planear_envio(
            &l(&["Assets/Escena.unity", "Assets/Otro.cs"]),
            &cambiados,
            &nuevos
        )
        .is_err());
        let plan = planear_envio(
            &l(&["Assets\\Escena.unity", "Assets/IA/A.cs"]),
            &cambiados,
            &nuevos,
        )
        .unwrap();
        assert_eq!(
            plan,
            l(&[
                "Assets/IA",
                "Assets/IA.meta",
                "Assets/IA/A.cs",
                "Assets/IA/A.cs.meta"
            ])
        );
        assert!(planear_envio(&cambiados, &cambiados, &nuevos)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn los_archivos_salen_resumidos_y_por_paginas() {
        let archivos: Vec<diff::ArchivoDiff> = (0..70)
            .flat_map(|n| [format!("/Assets/S{n}.cs"), format!("/Assets/S{n}.cs.meta")])
            .map(|ruta| {
                serde_json::from_value(
                    json!({ "ruta": ruta, "ruta_anterior": null, "estado": "agregado",
                    "binario": false, "aviso": null, "lineas": null }),
                )
                .unwrap()
            })
            .collect();
        let v = pagina_de_archivos(&archivos, &Args::default());
        assert_eq!((&v["total"], &v["meta_ocultos"]), (&json!(70), &json!(70)));
        assert_eq!(v["por_extension"], json!({ ".cs": 70 }));
        assert_eq!(v["siguiente"], 60);
        let v = pagina_de_archivos(
            &archivos,
            &Args {
                desde: 60,
                ..Default::default()
            },
        );
        assert_eq!(v["archivos"].as_array().unwrap().len(), 10);
        assert_eq!(v["siguiente"], Value::Null);
        let filtro = Args {
            filtro: Some("s69.CS".into()),
            incluir_meta: true,
            ..Default::default()
        };
        assert_eq!(pagina_de_archivos(&archivos, &filtro)["total"], 2);
    }

    #[test]
    fn plantillas() {
        let e = AppState::default();
        let pedir = |m: Value| responder(&e, &m.to_string()).texto.unwrap();
        assert!(pedir(json!({ "id": 1, "method": "prompts/list" })).contains("trabajar_tarea"));
        let get = |args: Value| {
            pedir(
                json!({ "id": 1, "method": "prompts/get", "params": { "name": "revisar_tarea", "arguments": args } }),
            )
        };
        assert!(get(json!({ "id": "T-7" })).contains("tarea T-7 de"));
        assert!(get(json!({})).contains("-32602"));
    }

    #[test]
    fn el_diff_solo_lleva_lo_cambiado_y_su_contexto() {
        let antes: String = (1..=50).map(|n| format!("l{n}\n")).collect();
        let despues = antes.replace("l25\n", "nueva\n");
        let (texto, recortado) =
            lineas_cercanas(&diff::comparar_lineas(&antes, &despues), MAX_LINEAS);
        assert!(!recortado);
        assert_eq!(texto.lines().count(), 9);
        assert!(texto.starts_with("@@ línea 22 @@\n l22\n"));
        assert!(texto.contains("-l25\n") && texto.contains("+nueva\n"));
        let muchas = diff::comparar_lineas("", &"x\n".repeat(MAX_LINEAS + 1));
        let (_, recortado) = lineas_cercanas(&muchas, MAX_LINEAS);
        assert!(recortado);
    }
}
