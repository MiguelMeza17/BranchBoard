//! Comentarios de una tarea: los escribe una persona o una IA conectada por MCP a su nombre.
//! Viajan como evento `comentar_tarea`; el autor es siempre el del evento.

use std::collections::BTreeSet;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::db::notificaciones::Notificacion;
use crate::db::{tareas as db_tareas, usuarios};
use crate::error::{Error, Resultado};
use crate::eventos::{self, Evento};
use crate::modelo::{normalizar_email, TipoNotificacion};
use crate::notificaciones::emitir_si_falta;

pub const TIPOS: &[&str] = &["comentar_tarea"];

const MAX_TEXTO: usize = 4000;
const MAX_IA: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comentario {
    pub id: String,
    pub tarea_id: String,
    /// Correo de la persona; si lo escribió una IA, la persona que la conectó.
    pub autor: String,
    pub texto: String,
    pub fecha: String,
    /// Nombre de la IA que lo escribió; `None` si fue la persona.
    pub ia: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    id: String,
    tarea_id: String,
    texto: String,
    #[serde(default)]
    ia: Option<String>,
}

fn guardar(c: &Connection, autor: &str, p: &Payload, fecha: &str) -> Resultado<Comentario> {
    let texto = p.texto.trim();
    if texto.is_empty() {
        return Err(Error::Validacion("Escribe el comentario".into()));
    }
    if texto.chars().count() > MAX_TEXTO {
        return Err(Error::Validacion(format!(
            "El comentario supera los {MAX_TEXTO} caracteres"
        )));
    }
    let comentario = Comentario {
        id: p.id.clone(),
        tarea_id: db_tareas::obtener(c, p.tarea_id.trim())?.id,
        autor: normalizar_email(autor),
        texto: texto.to_string(),
        fecha: fecha.to_string(),
        ia: p
            .ia
            .as_deref()
            .map(|n| n.trim().chars().take(MAX_IA).collect::<String>())
            .filter(|n| !n.is_empty()),
    };
    c.execute(
        "INSERT OR IGNORE INTO comentarios_tarea (id, tarea_id, autor, texto, fecha, ia)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            comentario.id,
            comentario.tarea_id,
            comentario.autor,
            comentario.texto,
            comentario.fecha,
            comentario.ia
        ],
    )?;
    avisar(c, &comentario)?;
    Ok(comentario)
}

/// A quien la tiene a cargo y a quien la creó, menos a quien comenta.
fn avisar(c: &Connection, comentario: &Comentario) -> Resultado<()> {
    let tarea = db_tareas::obtener(c, &comentario.tarea_id)?;
    let quien = usuarios::buscar(c, &comentario.autor)?
        .map(|u| u.nombre)
        .unwrap_or_else(|| "Un compañero".into());
    let para: BTreeSet<String> = tarea
        .asignado_a
        .iter()
        .chain([&tarea.creado_por])
        .map(|correo| normalizar_email(correo))
        .filter(|correo| !correo.is_empty() && *correo != comentario.autor)
        .collect();
    for correo in para {
        emitir_si_falta(
            c,
            &Notificacion {
                id: format!("noti_{}_{correo}", comentario.id),
                tipo: TipoNotificacion::Mensaje,
                para: correo,
                titulo: format!("{quien} comentó en {}", tarea.id),
                cuerpo: comentario.texto.chars().take(200).collect(),
                leida: false,
                fecha: comentario.fecha.clone(),
                tarea_id: Some(tarea.id.clone()),
                accionable: false,
            },
        )?;
    }
    Ok(())
}

pub fn comentar(
    c: &Connection,
    autor: &str,
    tarea_id: &str,
    texto: &str,
    ia: Option<&str>,
    ahora: &str,
) -> Resultado<Comentario> {
    let payload = Payload {
        id: format!("com_{}", eventos::uuid()),
        tarea_id: tarea_id.trim().to_string(),
        texto: texto.trim().to_string(),
        ia: ia.map(str::to_string),
    };
    let mut ev = Evento::nuevo(
        TIPOS[0],
        Some(&payload.tarea_id),
        autor,
        serde_json::to_value(&payload).map_err(|e| Error::Interno(e.to_string()))?,
    );
    ev.timestamp = ahora.to_string();
    let mut nuevo = None;
    eventos::publicar(c, &ev, |tx| {
        nuevo = Some(guardar(tx, autor, &payload, ahora)?);
        Ok(())
    })?;
    nuevo.ok_or_else(|| Error::Interno("no se guardó el comentario".into()))
}

pub fn aplicar_evento(c: &Connection, evento: &Evento) -> Resultado<()> {
    crate::identidad::permisos::usuario_actual(c, &evento.usuario)?;
    let payload: Payload = serde_json::from_value(evento.payload.clone())
        .map_err(|e| Error::Validacion(format!("comentar_tarea inválido: {e}")))?;
    guardar(c, &evento.usuario, &payload, &evento.timestamp)?;
    Ok(())
}

/// Del más antiguo al más nuevo.
pub fn de_tarea(c: &Connection, tarea_id: &str) -> Resultado<Vec<Comentario>> {
    let mut consulta = c.prepare(
        "SELECT id, tarea_id, autor, texto, fecha, ia FROM comentarios_tarea
         WHERE tarea_id = ?1 ORDER BY fecha, rowid",
    )?;
    let lista = consulta
        .query_map([tarea_id.trim()], |f| {
            Ok(Comentario {
                id: f.get(0)?,
                tarea_id: f.get(1)?,
                autor: f.get(2)?,
                texto: f.get(3)?,
                fecha: f.get(4)?,
                ia: f.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lista)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::usuarios::{self, Usuario};
    use crate::db::Db;
    use crate::eventos::lectura::{aplicar_evento, Aplicacion};
    use crate::modelo::{Rol, TipoTarea};

    const ANA: &str = "ana@virustf.dev";
    const AHORA: &str = "2026-12-30T10:00:00.000Z";

    fn db() -> Db {
        let db = Db::en_memoria().unwrap();
        usuarios::insertar(
            db.conexion(),
            &Usuario {
                email: ANA.into(),
                nombre: "Ana".into(),
                apellido: String::new(),
                rol: Rol::Tester,
                fecha_alta: "2026-12-30".into(),
            },
        )
        .unwrap();
        let t = db_tareas::Tarea::nueva("T-101", "Uno", TipoTarea::Audio, ANA, "2026-12-30");
        db_tareas::insertar(db.conexion(), &t).unwrap();
        db
    }

    #[test]
    fn avisa_a_quien_la_creo_o_la_lleva_pero_no_a_quien_comenta() {
        const LEO: &str = "leo@virustf.dev";
        let base = db();
        let c = base.conexion();
        crate::identidad::equipo::alta_de_prueba(c, LEO, Rol::Lider, "2026-12-30");
        let cuantas = |correo: &str| {
            crate::db::notificaciones::de_usuario(c, correo)
                .unwrap()
                .len()
        };
        comentar(c, ANA, "T-101", "mío", None, AHORA).unwrap();
        assert_eq!((cuantas(ANA), cuantas(LEO)), (0, 0));
        comentar(c, LEO, "T-101", "revisa esto", None, AHORA).unwrap();
        assert_eq!((cuantas(ANA), cuantas(LEO)), (1, 0));
    }

    #[test]
    fn se_guarda_viaja_una_sola_vez_y_se_va_con_la_tarea() {
        let (a, b) = (db(), db());
        let c = a.conexion();
        let nuevo = comentar(c, ANA, "T-101", " listo ", Some("Claude"), AHORA).unwrap();
        assert_eq!(
            (nuevo.texto.as_str(), nuevo.ia.as_deref()),
            ("listo", Some("Claude"))
        );
        assert!(comentar(c, ANA, "T-101", "  ", None, AHORA).is_err());
        assert!(comentar(c, ANA, "T-101", &"x".repeat(4001), None, AHORA).is_err());
        assert!(comentar(c, ANA, "T-999", "x", None, AHORA).is_err());
        assert_eq!(de_tarea(c, "T-101").unwrap(), std::slice::from_ref(&nuevo));

        let mut ev = Evento::nuevo(
            TIPOS[0],
            Some("T-101"),
            ANA,
            serde_json::json!({ "id": nuevo.id, "tarea_id": "T-101", "texto": "listo", "ia": "Claude", "autor": "otra@virustf.dev" }),
        );
        ev.timestamp = AHORA.into();
        for _ in 0..2 {
            assert_eq!(
                aplicar_evento(b.conexion(), &ev).unwrap(),
                Aplicacion::Aplicado
            );
        }
        assert_eq!(de_tarea(b.conexion(), "T-101").unwrap(), [nuevo]);
        ev.usuario = "ajena@virustf.dev".into();
        assert!(matches!(
            aplicar_evento(b.conexion(), &ev).unwrap(),
            Aplicacion::Descartado(_)
        ));

        db_tareas::borrar_fila(c, "T-101").unwrap();
        assert!(de_tarea(c, "T-101").unwrap().is_empty());
    }
}
