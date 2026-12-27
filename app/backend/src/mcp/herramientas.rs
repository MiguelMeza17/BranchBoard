//! Lo que la IA puede hacer: leer y planificar aquí; el trabajo, las revisiones, los sprints y el equipo en
//! [`super::acciones`]. Puede lo mismo que la persona en la app, con su rol.

use std::collections::HashMap;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use super::acciones;
use crate::comandos::{sprints, tareas as comandos};
use crate::db::tareas::Tarea;
use crate::db::{configuracion, usuarios};
use crate::diff;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::{normalizar_email, TipoTarea};
use crate::tareas::{CambiosTarea, DatosNuevaTarea, DatosNuevaTareaConSubtareas};

/// Líneas de un archivo que se mandan a la IA; un asset de Unity puede traer cientos de miles.
const MAX_LINEAS: usize = 1500;

pub(super) struct Herramienta {
    pub nombre: &'static str,
    pub descripcion: &'static str,
    pub escribe: bool,
    /// `(propiedades, obligatorias)` del JSON Schema.
    pub datos: fn() -> (Value, &'static [&'static str]),
}

pub(super) fn texto(descripcion: &str) -> Value {
    json!({ "type": "string", "description": descripcion })
}

pub(super) fn tipos() -> Value {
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

fn solo_id() -> (Value, &'static [&'static str]) {
    (json!({ "id": texto("Id de la tarea, ej. T-101") }), &["id"])
}

const HERRAMIENTAS: &[Herramienta] = &[
    Herramienta {
        nombre: "ver_proyecto",
        descripcion: "Proyecto abierto, quién usa la app y su rol, el equipo y cuántas tareas hay por estado.",
        escribe: false,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "listar_tareas",
        descripcion: "Tareas del proyecto, resumidas. Sin filtros devuelve todas menos las terminadas.",
        escribe: false,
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
        descripcion: "Una tarea completa: detalles, subtareas y check-ins.",
        escribe: false,
        datos: solo_id,
    },
    Herramienta {
        nombre: "listar_sprints",
        descripcion: "Sprints (con_fecha = true) y backlogs (con_fecha = false).",
        escribe: false,
        datos: || (json!({}), &[]),
    },
    Herramienta {
        nombre: "ver_avance",
        descripcion: "Avance general (todas las tareas del proyecto), o el de un sprint o backlog.",
        escribe: false,
        datos: || {
            (
                json!({ "sprint_id": texto("Id del sprint"), "backlog_id": texto("Id del backlog") }),
                &[],
            )
        },
    },
    Herramienta {
        nombre: "cambios_de_rama",
        descripcion: "Archivos que cambió la rama de una tarea. Con `changeset`, solo los de ese check-in.",
        escribe: false,
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "changeset": texto("Número del check-in, opcional") }),
                &["id"],
            )
        },
    },
    Herramienta {
        nombre: "cambios_de_archivo",
        descripcion: "Diferencias de un archivo de la rama de una tarea, línea por línea (+ agregada, - borrada).",
        escribe: false,
        datos: || {
            (
                json!({
                    "id": texto("Id de la tarea"),
                    "ruta": texto("Ruta tal como la da cambios_de_rama"),
                    "changeset": texto("Número del check-in, opcional"),
                }),
                &["id", "ruta"],
            )
        },
    },
    Herramienta {
        nombre: "crear_tarea",
        descripcion: "Crea una tarea individual o una subtarea.",
        escribe: true,
        datos: || (datos_tarea(), &["titulo", "tipo"]),
    },
    Herramienta {
        nombre: "crear_subtarea_con_cambios",
        descripcion: "Crea una subtarea con su rama y le pasa TODOS los cambios sin enviar de la tarea padre. Cambia la carpeta del proyecto a la rama nueva, así que úsala solo si la persona pidió mover sus cambios, y pídele antes que guarde la escena en Unity.",
        escribe: true,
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
        escribe: true,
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
        escribe: true,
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
        escribe: true,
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
        escribe: true,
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
        escribe: true,
        datos: || {
            (
                json!({ "id": texto("Id de la tarea"), "backlog_id": texto("Id del backlog") }),
                &["id"],
            )
        },
    },
];

fn todas() -> impl Iterator<Item = &'static Herramienta> {
    HERRAMIENTAS.iter().chain(acciones::ACCIONES)
}

fn buscar(nombre: &str) -> Option<&'static Herramienta> {
    todas().find(|h| h.nombre == nombre)
}

pub fn existe(nombre: &str) -> bool {
    buscar(nombre).is_some()
}

pub fn escribe(nombre: &str) -> bool {
    buscar(nombre).is_some_and(|h| h.escribe)
}

pub fn lista() -> Vec<Value> {
    todas()
        .map(|h| {
            let (propiedades, obligatorias) = (h.datos)();
            json!({
                "name": h.nombre,
                "description": h.descripcion,
                "inputSchema": {
                    "type": "object",
                    "properties": propiedades,
                    "required": obligatorias,
                },
                "annotations": { "readOnlyHint": !h.escribe, "destructiveHint": acciones::IRREVERSIBLES.contains(&h.nombre) },
            })
        })
        .collect()
}

pub(super) fn leer<T: DeserializeOwned>(args: Value) -> Resultado<T> {
    serde_json::from_value(args).map_err(|e| Error::Validacion(format!("Datos inválidos: {e}")))
}

/// Un opcional vacío es lo mismo que no mandarlo.
pub(super) fn opcional(valor: &Option<String>) -> Option<&str> {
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
    ruta: String,
    titulo: Option<String>,
    detalles: Option<String>,
    motivo: Option<String>,
    tipo: Option<TipoTarea>,
    fecha_limite: Option<String>,
}

pub fn usar(estado: &AppState, nombre: &str, mut args: Value) -> Resultado<Value> {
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

    let a: Args = leer(args.clone())?;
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
            let archivos: Vec<_> = d
                .archivos
                .iter()
                .map(|f| json!({ "ruta": f.ruta, "ruta_anterior": f.ruta_anterior, "estado": f.estado, "binario": f.binario }))
                .collect();
            Ok(json!(archivos))
        }
        "cambios_de_archivo" => {
            let d = diff::consultar_en(estado, a.id.trim(), opcional(&a.changeset), Some(&a.ruta))?;
            let f = d
                .archivos
                .first()
                .ok_or_else(|| Error::NoEncontrado("el archivo".into()))?;
            let (lineas, recortado) = lineas_cercanas(f.lineas.as_deref().unwrap_or_default());
            Ok(json!({
                "ruta": f.ruta, "estado": f.estado, "binario": f.binario, "aviso": f.aviso,
                "diferencias": lineas, "recortado": recortado,
            }))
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
        _ => acciones::usar(estado, nombre, args),
    }
}

pub(super) fn a_json(valor: impl serde::Serialize) -> Resultado<Value> {
    serde_json::to_value(valor).map_err(|e| Error::Interno(e.to_string()))
}

pub(super) fn obtener(estado: &AppState, id: &str) -> Resultado<Tarea> {
    let id = id.trim();
    comandos::listar_tareas_en(estado)?
        .into_iter()
        .find(|t| t.id == id && !t.eliminada)
        .ok_or_else(|| Error::NoEncontrado(format!("la tarea {id}")))
}

/// Correo → nombre. A la IA no se le mandan correos.
pub(super) struct Nombres(HashMap<String, String>);

impl Nombres {
    pub fn cargar(estado: &AppState) -> Resultado<Self> {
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

    pub fn de(&self, email: &str) -> String {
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

pub(super) fn resumenes(estado: &AppState, tareas: &[Tarea]) -> Resultado<Value> {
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
    Ok(v)
}

/// Las líneas cambiadas con 3 de contexto, como en un diff normal. El segundo valor dice si se cortó.
fn lineas_cercanas(lineas: &[diff::LineaDiff]) -> (String, bool) {
    const CONTEXTO: usize = 3;
    let mut cerca = vec![false; lineas.len()];
    for (i, _) in lineas.iter().enumerate().filter(|(_, l)| l.tipo != "igual") {
        let fin = (i + CONTEXTO + 1).min(lineas.len());
        cerca[i.saturating_sub(CONTEXTO)..fin].fill(true);
    }
    let (mut salida, mut puestas, mut anterior) = (String::new(), 0, None);
    for (i, l) in lineas.iter().enumerate().filter(|(i, _)| cerca[*i]) {
        if puestas == MAX_LINEAS {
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
    fn respeta_el_rol() {
        let e = proyecto(DEV);
        let t = bien(
            &e,
            "crear_tarea",
            json!({ "titulo": "Mía", "tipo": "Scripting" }),
        );
        assert_eq!(t[0]["pendiente_aprobacion"], true);
        let id = &t[0]["id"];
        for (h, args) in [
            ("asignar_a_sprint", json!({ "id": id, "sprint_id": "S-1" })),
            ("aprobar_tarea", json!({ "id": id })),
            (
                "asignar_tarea",
                json!({ "id": id, "persona": "Ana Prueba" }),
            ),
            (
                "crear_sprint",
                json!({ "nombre": "Uno", "duracion_dias": 7 }),
            ),
            ("cerrar_sprint", json!({ "sprint_id": "S-1" })),
            ("eliminar_definitivamente", json!({ "id": id })),
        ] {
            let (texto, fallo, cambio) = llamar(&e, h, args);
            assert!(fallo && !cambio, "{h}: {texto}");
            assert_eq!(texto, Error::SinPermiso.to_string(), "{h}");
        }
        let m = json!({ "id": 1, "method": "tools/call", "params": { "name": "inventada" } });
        assert!(responder(&e, &m.to_string())
            .texto
            .unwrap()
            .contains("-32602"));
    }

    #[test]
    fn el_administrador_puede_lo_mismo_que_en_la_app() {
        let e = proyecto(DEV);
        let t = bien(
            &e,
            "crear_tarea",
            json!({ "titulo": "Puerta", "tipo": "Scripting" }),
        );
        let id = &t[0]["id"];
        e.fijar_usuario(Some(ADMIN));
        let t = bien(&e, "aprobar_tarea", json!({ "id": id }));
        assert_eq!(t[0]["pendiente_aprobacion"], false);
        let s = bien(
            &e,
            "crear_sprint",
            json!({ "nombre": "Uno", "duracion_dias": 7 }),
        );
        assert_eq!(s["con_fecha"], true);
        let b = bien(&e, "crear_sprint", json!({ "nombre": "Ideas" }));
        assert_eq!(b["con_fecha"], false);
        bien(
            &e,
            "asignar_a_backlog",
            json!({ "id": id, "backlog_id": b["id"] }),
        );
        let (_, fallo, _) = llamar(
            &e,
            "pasar_backlog_a_sprint",
            json!({ "sprint_id": s["id"] }),
        );
        assert!(fallo, "sin backlog no mueve nada");
        let t = bien(
            &e,
            "pasar_backlog_a_sprint",
            json!({ "backlog_id": b["id"], "sprint_id": s["id"] }),
        );
        assert_eq!(t[0]["sprint_id"], s["id"]);
        let (texto, fallo, cambio) =
            llamar(&e, "hacer_checkin", json!({ "id": id, "titulo": "Avance" }));
        assert!(
            fallo && !cambio && texto.contains("no tiene rama"),
            "{texto}"
        );
        let (_, fallo, _) = llamar(&e, "eliminar_tarea", json!({ "id": id }));
        assert!(fallo, "eliminar pide motivo");
        bien(
            &e,
            "eliminar_tarea",
            json!({ "id": id, "motivo": "Repetida" }),
        );
        let (texto, fallo, _) = llamar(&e, "listar_papelera", json!({}));
        assert!(!fallo && texto.contains("Puerta") && !texto.contains('@'));
        bien(&e, "eliminar_definitivamente", json!({ "id": id }));
        assert_eq!(bien(&e, "listar_papelera", json!({})), json!([]));
    }

    #[test]
    fn cada_herramienta_se_atiende_y_no_se_repite() {
        // Sin proyecto todas fallan, pero ninguna por no existir.
        let e = AppState::default();
        let mut vistas = std::collections::HashSet::new();
        for h in todas() {
            assert!(vistas.insert(h.nombre), "{} repetida", h.nombre);
            let (texto, fallo, _) = llamar(&e, h.nombre, json!({}));
            assert!(
                fallo && !texto.contains("la herramienta"),
                "{}: {texto}",
                h.nombre
            );
            let (propiedades, obligatorias) = (h.datos)();
            for o in obligatorias {
                assert!(propiedades.get(o).is_some(), "{}: {o}", h.nombre);
            }
        }
        for i in acciones::IRREVERSIBLES {
            assert!(escribe(i), "{i}");
        }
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
            todas().count()
        );
        assert!(responder(&e, "no es json")
            .texto
            .unwrap()
            .contains("-32700"));
        let (_, fallo, _) = llamar(&e, "listar_tareas", json!({}));
        assert!(fallo);
    }

    #[test]
    fn el_diff_solo_lleva_lo_cambiado_y_su_contexto() {
        let antes: String = (1..=50).map(|n| format!("l{n}\n")).collect();
        let despues = antes.replace("l25\n", "nueva\n");
        let (texto, recortado) = lineas_cercanas(&diff::comparar_lineas(&antes, &despues));
        assert!(!recortado);
        assert_eq!(texto.lines().count(), 9);
        assert!(texto.starts_with("@@ línea 22 @@\n l22\n"));
        assert!(texto.contains("-l25\n") && texto.contains("+nueva\n"));
        let (_, recortado) =
            lineas_cercanas(&diff::comparar_lineas("", &"x\n".repeat(MAX_LINEAS + 1)));
        assert!(recortado);
    }
}
