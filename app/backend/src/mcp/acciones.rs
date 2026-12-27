//! Acciones de la IA sobre el trabajo, las revisiones, los sprints y el equipo: las mismas que la persona
//! puede hacer en la app, con su rol. Cada una llama al `_en` del comando, que revisa el permiso y las
//! reglas; aquí no se decide quién puede qué.

use serde::Deserialize;
use serde_json::{json, Value};

use super::herramientas::{
    a_json, leer, obtener, opcional, resumenes, texto, tipos, Herramienta, Nombres,
};
use crate::comandos::{sprints, tareas as comandos, usuarios as equipo};
use crate::db::commits::{CambioPrestado, Commit};
use crate::db::usuarios;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::{normalizar_email, EstadoTarea, Rol, TipoTarea};
use crate::servidor::LlaveroSistema;
use crate::supabase::{ClienteSupabase, Entorno};
use crate::{descarte_pendientes, entrantes, guardados};

type Esquema = (Value, &'static [&'static str]);

const fn lee(
    nombre: &'static str,
    descripcion: &'static str,
    datos: fn() -> Esquema,
) -> Herramienta {
    Herramienta {
        nombre,
        descripcion,
        escribe: false,
        datos,
    }
}

const fn hace(
    nombre: &'static str,
    descripcion: &'static str,
    datos: fn() -> Esquema,
) -> Herramienta {
    Herramienta {
        nombre,
        descripcion,
        escribe: true,
        datos,
    }
}

fn nada() -> Esquema {
    (json!({}), &[])
}

fn id() -> Value {
    texto("Id de la tarea, ej. T-101")
}

fn solo_id() -> Esquema {
    (json!({ "id": id() }), &["id"])
}

fn id_y_motivo() -> Esquema {
    (
        json!({ "id": id(), "motivo": texto("Motivo, obligatorio") }),
        &["id", "motivo"],
    )
}

fn id_y_persona() -> Esquema {
    (
        json!({ "id": id(), "persona": texto("Nombre como sale en ver_proyecto, o \"yo\"") }),
        &["id", "persona"],
    )
}

fn id_y_guardado() -> Esquema {
    (
        json!({ "id": id(), "guardado": { "type": "integer", "description": "Número que da cambios_guardados" } }),
        &["id", "guardado"],
    )
}

fn id_y_changeset() -> Esquema {
    (
        json!({ "id": id(), "changeset": texto("Número del check-in (ver ver_tarea)") }),
        &["id", "changeset"],
    )
}

fn id_y_llevar() -> Esquema {
    (
        json!({
            "id": id(),
            "llevar_cambios": { "type": "boolean", "description": "Llevar a esa rama los cambios sin enviar" },
        }),
        &["id"],
    )
}

fn roles() -> Value {
    let nombres: Vec<_> = Rol::TODOS.iter().map(|r| r.como_texto()).collect();
    json!({ "type": "string", "enum": nombres })
}

fn persona_y_rol() -> Esquema {
    (
        json!({ "persona": texto("Nombre como sale en ver_proyecto"), "rol": roles() }),
        &["persona", "rol"],
    )
}

/// Lo que no se puede deshacer desde la app: la IA lo recibe marcado (`destructiveHint`).
pub const IRREVERSIBLES: &[&str] = &[
    "borrar_progreso",
    "descartar_cambios",
    "descartar_guardados",
    "eliminar_checkin",
    "eliminar_definitivamente",
    "quitar_del_equipo",
];

pub const ACCIONES: &[Herramienta] = &[
    // Carpeta del proyecto y envíos.
    lee(
        "cambios_pendientes",
        "Rama en la que está la carpeta del proyecto y sus archivos sin enviar.",
        nada,
    ),
    hace(
        "hacer_checkin",
        "Envía (check-in) TODOS los cambios sin enviar de la carpeta a la rama de la tarea. La tarea tiene que estar a cargo de la persona y la carpeta en su rama. Mira antes cambios_pendientes.",
        || {
            (
                json!({
                    "id": id(),
                    "titulo": texto("Título del envío"),
                    "descripcion": texto("Qué se hizo, opcional"),
                    "tipo": tipos(),
                }),
                &["id", "titulo"],
            )
        },
    ),
    hace(
        "tomar_tarea",
        "La persona toma la tarea: crea su rama si falta y cambia la carpeta del proyecto a ella.",
        id_y_llevar,
    ),
    hace(
        "cambiar_a_rama",
        "Cambia la carpeta del proyecto a la rama de una tarea.",
        id_y_llevar,
    ),
    hace(
        "volver_a_dev",
        "Cambia la carpeta del proyecto a la rama dev.",
        nada,
    ),
    lee(
        "cambios_por_recibir",
        "Check-ins de la rama de la tarea que la carpeta todavía no tiene.",
        solo_id,
    ),
    hace(
        "recibir_cambios",
        "Trae a la carpeta los cambios por recibir de la rama de la tarea.",
        solo_id,
    ),
    lee(
        "cambios_guardados",
        "Cambios que la persona guardó para después.",
        nada,
    ),
    hace(
        "guardar_cambios",
        "Guarda para después los cambios sin enviar de la tarea y deja la carpeta limpia.",
        solo_id,
    ),
    hace(
        "recuperar_cambios",
        "Devuelve a la carpeta unos cambios guardados.",
        id_y_guardado,
    ),
    hace(
        "descartar_guardados",
        "Borra unos cambios guardados. No se puede deshacer.",
        id_y_guardado,
    ),
    lee(
        "preparar_descarte",
        "Muestra qué cambios sin enviar se perderían y da el plan_id para descartar_cambios (vale 2 minutos).",
        || {
            (
                json!({ "id": id(), "ruta": texto("Un solo archivo; sin ella, todos") }),
                &["id"],
            )
        },
    ),
    hace(
        "descartar_cambios",
        "Descarta los cambios sin enviar de un plan de preparar_descarte. No se puede deshacer.",
        || {
            (
                json!({ "plan_id": texto("El que dio preparar_descarte") }),
                &["plan_id"],
            )
        },
    ),
    hace(
        "eliminar_checkin",
        "Borra del historial un check-in de la tarea. No se puede deshacer.",
        id_y_changeset,
    ),
    lee(
        "cambios_prestados",
        "Cambios que una tarea trajo de otra.",
        solo_id,
    ),
    hace(
        "traer_cambios",
        "Trae a una tarea los cambios de otra, o solo los de un check-in.",
        || {
            (
                json!({
                    "id": texto("Tarea que recibe"),
                    "origen_id": texto("Tarea de donde salen"),
                    "changeset": texto("Número del check-in, opcional"),
                }),
                &["id", "origen_id"],
            )
        },
    ),
    hace(
        "devolver_cambios_prestados",
        "Quita de la rama los cambios que se trajeron de otra tarea.",
        || {
            (
                json!({ "prestamo_id": texto("Id que da cambios_prestados") }),
                &["prestamo_id"],
            )
        },
    ),
    // Estado, responsable y aprobación.
    hace(
        "cambiar_estado",
        "Cambia el estado de una tarea, ej. a \"en revisión\". Terminarla es con autorizar_revision.",
        || {
            (
                json!({ "id": id(), "estado": { "type": "string", "enum": ["por hacer", "en producción", "en revisión"] } }),
                &["id", "estado"],
            )
        },
    ),
    hace("asignar_tarea", "Pone a alguien del equipo a cargo de la tarea.", id_y_persona),
    hace("dejar_tarea", "La persona deja de estar a cargo de la tarea.", solo_id),
    hace("quitar_responsable", "Deja la tarea sin nadie a cargo.", solo_id),
    hace("aprobar_tarea", "Aprueba una tarea nueva pendiente de aprobación.", solo_id),
    hace(
        "advertir_tarea",
        "Avisa a quien creó una tarea pendiente qué debe corregir, sin aprobarla.",
        || {
            (
                json!({ "id": id(), "mensaje": texto("Qué debe corregir") }),
                &["id", "mensaje"],
            )
        },
    ),
    hace("aprobar_edicion", "Aprueba la edición pendiente de una tarea.", solo_id),
    hace(
        "rechazar_edicion",
        "Rechaza la edición pendiente y devuelve los valores anteriores.",
        solo_id,
    ),
    // Revisión.
    hace("asignar_revisor", "Elige quién revisa una tarea en revisión.", id_y_persona),
    hace(
        "autorizar_revision",
        "Autoriza una tarea en revisión: une su rama a la de su tarea padre, o a dev si no tiene, y la termina. Si hay conflicto no cambia nada y lo devuelve.",
        solo_id,
    ),
    hace(
        "rechazar_revision",
        "Rechaza una tarea en revisión: vuelve a producción con el motivo.",
        id_y_motivo,
    ),
    hace(
        "reabrir_tarea",
        "Devuelve a revisión una tarea terminada.",
        id_y_motivo,
    ),
    // Quitar.
    hace(
        "borrar_progreso",
        "Revierte los cambios de la rama de la tarea y de sus subtareas, y las deja por hacer.",
        solo_id,
    ),
    hace(
        "eliminar_tarea",
        "Manda la tarea y sus subtareas activas a la Papelera.",
        id_y_motivo,
    ),
    lee("listar_papelera", "Tareas en la Papelera.", nada),
    hace(
        "eliminar_definitivamente",
        "Borra una tarea de la Papelera, con sus subtareas y ramas. No se puede deshacer.",
        solo_id,
    ),
    // Sprints y equipo.
    hace(
        "crear_sprint",
        "Crea un sprint, con `duracion_dias`, o un backlog, sin ella.",
        || {
            (
                json!({
                    "nombre": texto("Nombre"),
                    "descripcion": texto("Opcional"),
                    "duracion_dias": { "type": "integer", "minimum": 1 },
                }),
                &["nombre"],
            )
        },
    ),
    hace("cerrar_sprint", "Cierra un sprint.", || {
        (
            json!({ "sprint_id": texto("Id del sprint") }),
            &["sprint_id"],
        )
    }),
    hace(
        "pasar_backlog_a_sprint",
        "Pasa a un sprint las tareas de un backlog.",
        || {
            (
                json!({ "backlog_id": texto("Id del backlog"), "sprint_id": texto("Id del sprint") }),
                &["backlog_id", "sprint_id"],
            )
        },
    ),
    hace(
        "agregar_al_equipo",
        "Agrega a alguien al proyecto por su correo, o lo invita si no tiene cuenta.",
        || {
            (
                json!({ "correo": texto("Correo que dio la persona"), "rol": roles() }),
                &["correo", "rol"],
            )
        },
    ),
    hace("cambiar_rol", "Cambia el rol de alguien del equipo.", persona_y_rol),
    hace(
        "quitar_del_equipo",
        "Quita a alguien del proyecto; pierde el acceso de inmediato.",
        || {
            (
                json!({ "persona": texto("Nombre como sale en ver_proyecto") }),
                &["persona"],
            )
        },
    ),
];

#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    id: String,
    titulo: String,
    descripcion: String,
    tipo: Option<TipoTarea>,
    llevar_cambios: bool,
    guardado: i64,
    ruta: Option<String>,
    plan_id: String,
    changeset: Option<String>,
    origen_id: String,
    prestamo_id: String,
    estado: Option<EstadoTarea>,
    persona: String,
    mensaje: String,
    motivo: String,
    nombre: String,
    duracion_dias: Option<u32>,
    sprint_id: String,
    backlog_id: String,
    correo: String,
    rol: Option<Rol>,
}

fn servidor() -> ClienteSupabase<LlaveroSistema> {
    ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema)
}

pub fn usar(estado: &AppState, nombre: &str, args: Value) -> Resultado<Value> {
    let a: Args = leer(args)?;
    let id = a.id.trim();
    let una = |t| resumenes(estado, &[t]);
    let falta = |que: &str| Error::Validacion(format!("Falta {que}"));
    match nombre {
        "cambios_pendientes" => {
            let p = comandos::cambios_pendientes_en(estado, None)?;
            Ok(json!({ "rama_actual": p.rama_actual, "archivos": p.archivos_detallados }))
        }
        "hacer_checkin" => {
            let t = obtener(estado, id)?;
            let rama = t.rama_asociada.as_deref().ok_or_else(|| {
                Error::Validacion(format!("{id} todavía no tiene rama: tómala antes"))
            })?;
            let tipo = a.tipo.unwrap_or(t.tipo);
            let c = comandos::hacer_checkin_en(estado, rama, &a.titulo, &a.descripcion, tipo)?;
            Ok(json!({ "changeset": c.hash, "rama": rama, "mensaje": c.mensaje, "fecha": c.fecha }))
        }
        "tomar_tarea" => {
            let ts = comandos::tomar_llevando_en(estado, id, a.llevar_cambios)?;
            resumenes(estado, &ts)
        }
        "cambiar_a_rama" => {
            let rama = if a.llevar_cambios {
                comandos::llevar_cambios_a_tarea_en(estado, id)?
            } else {
                comandos::cambiar_a_rama_tarea_en(estado, id)?
            };
            Ok(json!({ "rama_actual": rama }))
        }
        "volver_a_dev" => Ok(json!({ "rama_actual": comandos::volver_a_dev_en(estado)? })),
        "cambios_por_recibir" => por_recibir(estado, entrantes::consultar_en(estado, id)?),
        "recibir_cambios" => por_recibir(estado, entrantes::unir_en(estado, id)?),
        "cambios_guardados" => a_json(guardados::listar_en(estado)?),
        "guardar_cambios" => a_json(guardados::guardar_en(estado, id)?),
        "recuperar_cambios" => {
            Ok(json!({ "rama_actual": guardados::recuperar_en(estado, id, a.guardado)? }))
        }
        "descartar_guardados" => {
            guardados::descartar_en(estado, id, a.guardado)?;
            Ok(json!({ "descartado": a.guardado }))
        }
        "preparar_descarte" => {
            let p = descarte_pendientes::preparar_en(estado, id, opcional(&a.ruta))?;
            Ok(json!({ "plan_id": p.id, "rama": p.rama, "todos": p.todos, "archivos": p.archivos }))
        }
        "descartar_cambios" => {
            let r = descarte_pendientes::descartar_en(estado, a.plan_id.trim(), "descartar")?;
            match r.error {
                Some(e) => Err(Error::Validacion(e)),
                None => Ok(json!({ "quedan_sin_enviar": r.pendientes.archivos })),
            }
        }
        "eliminar_checkin" => {
            let cs = opcional(&a.changeset).ok_or_else(|| falta("el número del check-in"))?;
            let quedan = comandos::eliminar_checkin_en(estado, id, cs, "eliminar")?;
            checkins(estado, &quedan)
        }
        "cambios_prestados" => {
            let nombres = Nombres::cargar(estado)?;
            Ok(comandos::listar_cambios_prestados_en(estado, Some(id))?
                .iter()
                .map(|p| prestamo(p, &nombres))
                .collect())
        }
        "traer_cambios" => {
            let p =
                comandos::traer_cambios_en(estado, id, a.origen_id.trim(), opcional(&a.changeset))?;
            Ok(prestamo(&p, &Nombres::cargar(estado)?))
        }
        "devolver_cambios_prestados" => {
            let p = comandos::devolver_cambios_prestados_en(estado, a.prestamo_id.trim())?;
            Ok(prestamo(&p, &Nombres::cargar(estado)?))
        }
        "cambiar_estado" => {
            let nuevo = a.estado.ok_or_else(|| falta("el estado"))?;
            // Terminarla así dejaría su rama sin unir.
            if nuevo == EstadoTarea::Terminada {
                return Err(Error::Validacion(
                    "Para terminarla usa autorizar_revision, que también une su rama".into(),
                ));
            }
            let r = comandos::cambiar_estado_revisado_en(estado, id, nuevo)?;
            Ok(
                json!({ "tareas": resumenes(estado, &r.tareas)?, "aviso_prestamos": r.aviso_prestamos }),
            )
        }
        "asignar_tarea" => {
            let ts = comandos::asignar_en(estado, id, &correo_de(estado, &a.persona)?)?;
            resumenes(estado, &ts)
        }
        "dejar_tarea" => una(comandos::desasignar_en(estado, id)?),
        "quitar_responsable" => una(comandos::quitar_responsable_en(estado, id)?),
        "aprobar_tarea" => una(comandos::aprobar_tarea_en(estado, id)?),
        "advertir_tarea" => {
            comandos::advertir_pendiente_en(estado, id, &a.mensaje)?;
            Ok(json!({ "avisado": id }))
        }
        "aprobar_edicion" => una(comandos::aprobar_modificacion_en(estado, id)?),
        "rechazar_edicion" => una(comandos::rechazar_modificacion_en(estado, id)?),
        "asignar_revisor" => una(comandos::asignar_revision_en(
            estado,
            id,
            &correo_de(estado, &a.persona)?,
        )?),
        "autorizar_revision" => {
            let r = comandos::autorizar_merge_en(estado, id)?;
            if let Some(c) = r.conflicto {
                return Ok(json!({ "autorizada": false, "conflicto": c }));
            }
            Ok(json!({ "autorizada": true, "tarea": una(obtener(estado, id)?)?[0] }))
        }
        "rechazar_revision" => {
            let ts = comandos::rechazar_revision_en(estado, id, &a.motivo)?;
            resumenes(estado, &ts)
        }
        "reabrir_tarea" => una(comandos::reabrir_en(estado, id, &a.motivo)?),
        "borrar_progreso" => {
            let ts = comandos::borrar_progreso_en(estado, id)?;
            resumenes(estado, &ts)
        }
        "eliminar_tarea" => {
            // La misma regla que pone la interfaz.
            if a.motivo.trim().chars().count() < 3 {
                return Err(falta("el motivo"));
            }
            let ts = comandos::eliminar_tarea_en(estado, id, &a.motivo)?;
            resumenes(estado, &ts)
        }
        "listar_papelera" => {
            let ts = comandos::listar_papelera_en(estado)?;
            resumenes(estado, &ts)
        }
        "eliminar_definitivamente" => {
            let p = comandos::eliminar_definitivamente_en(estado, id)?;
            let ids: Vec<_> = p.tareas.iter().map(|t| &t.id).collect();
            Ok(json!({ "eliminadas": ids, "ramas_sin_borrar": p.ramas_sin_borrar }))
        }
        "crear_sprint" => {
            let s = sprints::crear_sprint_en(
                estado,
                &a.nombre,
                &a.descripcion,
                a.duracion_dias.is_some(),
                a.duracion_dias,
            )?;
            Ok(
                json!({ "id": s.id, "nombre": s.nombre, "con_fecha": s.con_fecha, "fecha_fin": s.fecha_fin }),
            )
        }
        "cerrar_sprint" => {
            let s = sprints::cerrar_sprint_en(estado, a.sprint_id.trim())?;
            Ok(json!({ "id": s.id, "nombre": s.nombre, "cerrado": s.cerrado }))
        }
        "pasar_backlog_a_sprint" => {
            // Sin backlog el comando toma otras tareas: aquí siempre se pide.
            let backlog = Some(a.backlog_id.trim())
                .filter(|b| !b.is_empty())
                .ok_or_else(|| falta("el backlog"))?;
            let ts =
                sprints::asignar_backlog_a_sprint_en(estado, Some(backlog), a.sprint_id.trim())?;
            resumenes(estado, &ts)
        }
        "agregar_al_equipo" => {
            let rol = a.rol.ok_or_else(|| falta("el rol"))?;
            equipo::crear_en(estado, &servidor(), a.correo.trim(), rol)?;
            Ok(json!({ "agregado": true, "rol": rol }))
        }
        "cambiar_rol" => {
            let rol = a.rol.ok_or_else(|| falta("el rol"))?;
            let correo = correo_de(estado, &a.persona)?;
            equipo::cambiar_rol_en(estado, &servidor(), &correo, rol)?;
            Ok(json!({ "persona": a.persona, "rol": rol }))
        }
        "quitar_del_equipo" => {
            let correo = correo_de(estado, &a.persona)?;
            equipo::eliminar_en(estado, &servidor(), &correo)?;
            Ok(json!({ "quitado": a.persona }))
        }
        _ => Err(Error::NoEncontrado("la herramienta".into())),
    }
}

/// La IA nombra a la gente (no ve correos): con dos personas del mismo nombre no se adivina.
fn correo_de(estado: &AppState, persona: &str) -> Resultado<String> {
    let yo = estado.exigir_permiso("listar_tareas")?;
    let buscada = persona.trim().to_lowercase();
    if buscada == "yo" {
        return Ok(yo.email);
    }
    let lista = estado.con_db(|db| usuarios::listar(db.conexion()))?;
    let mut iguales = lista.iter().filter(|u| {
        let completo = format!("{} {}", u.nombre, u.apellido);
        completo.trim().to_lowercase() == buscada || normalizar_email(&u.email) == buscada
    });
    match (iguales.next(), iguales.next()) {
        (Some(u), None) => Ok(u.email.clone()),
        (Some(_), Some(_)) => Err(Error::Validacion(format!(
            "Hay más de una persona llamada {}: indica su correo",
            persona.trim()
        ))),
        _ => Err(Error::NoEncontrado(format!(
            "a {} en el equipo",
            persona.trim()
        ))),
    }
}

fn checkins(estado: &AppState, lista: &[Commit]) -> Resultado<Value> {
    let nombres = Nombres::cargar(estado)?;
    Ok(lista
        .iter()
        .map(|c| {
            json!({ "changeset": c.hash, "mensaje": c.mensaje, "autor": nombres.de(&c.autor), "fecha": c.fecha })
        })
        .collect())
}

fn prestamo(p: &CambioPrestado, nombres: &Nombres) -> Value {
    json!({
        "id": p.id, "tarea_id": p.tarea_id, "origen_id": p.origen_id, "changeset": p.hash,
        "autor": nombres.de(&p.autor), "fecha": p.fecha, "archivos": p.archivos,
    })
}

fn por_recibir(estado: &AppState, e: entrantes::CambiosEntrantes) -> Resultado<Value> {
    let nombres = Nombres::cargar(estado)?;
    let faltan: Vec<_> = e
        .changesets
        .iter()
        .map(|c| {
            json!({
                "changeset": c.changeset, "autor": nombres.de(&c.autor), "fecha": c.fecha,
                "comentario": c.comentario, "tarea_origen": c.tarea_origen,
            })
        })
        .collect();
    Ok(
        json!({ "rama": e.rama, "rama_actual": e.rama_actual, "en_rama": e.en_rama, "faltan": faltan }),
    )
}
