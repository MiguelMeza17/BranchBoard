//! Lo que debe cumplir una tarea para ir a revisión, además de las reglas de estado de `tareas.rs`.
//! Lo usan la app (botón y tablero) y el MCP. El paso automático de una tarea general, cuando llegan
//! todas sus subtareas, no pasa por aquí.

use crate::cm::lectura::rama_actual_workspace;
use crate::cm::Comando;
use crate::db::tareas::{self as db_tareas, Tarea};
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::EstadoTarea;
use crate::ramas;
use crate::servidor::{conectar, Changeset, LlaveroSistema};

/// Comentario del envío que deshace todo el progreso de una rama (#100): lo anterior ya no cuenta.
pub const DESHIZO_PROGRESO: &str = "Revertir progreso de ";

/// Se niega si hay cambios guardados para después o si la tarea está vacía. Lo que no se puede
/// consultar (sin Unity VC o sin conexión) no frena.
pub fn exigir_lista_para_revision(estado: &AppState, id: &str) -> Resultado<()> {
    let id = id.trim();
    if crate::guardados::cuantos(estado, id).unwrap_or(0) > 0 {
        return Err(Error::Validacion(format!(
            "{id} tiene cambios guardados sin enviar. Recupéralos y envíalos, o descártalos, antes de mandarla a revisión"
        )));
    }
    let (tarea, con_subtareas) = estado.con_db(|db| {
        let t = db_tareas::obtener(db.conexion(), id)?;
        let hijas = db_tareas::hijas(db.conexion(), &t.id)?;
        Ok((t, hijas.iter().any(|h| !h.eliminada)))
    })?;
    // Reabrir y rechazar parten de otros estados, y lo enviado directo a dev vive en otra rama.
    let directos = tarea
        .cambios_directos
        .as_ref()
        .is_some_and(|c| c.pendiente());
    if !matches!(
        tarea.estado,
        EstadoTarea::PorHacer | EstadoTarea::EnProduccion
    ) || directos
    {
        return Ok(());
    }
    let vacia = match tarea.rama_asociada.as_deref() {
        Some(rama) => esta_vacia(estado, rama).unwrap_or(false),
        None => !con_subtareas,
    };
    if !vacia {
        return Ok(());
    }
    Err(Error::Validacion(
        if hay_cambios_aqui(estado, &tarea).unwrap_or(false) {
            "Tienes cambios sin enviar: usa Enviar cambios primero"
        } else {
            "Esta tarea está vacía: envía al menos un cambio antes de mandarla a revisión"
        }
        .into(),
    ))
}

fn hay_cambios_aqui(estado: &AppState, tarea: &Tarea) -> Resultado<bool> {
    let Some(rama) = tarea.rama_asociada.as_deref() else {
        return Ok(false);
    };
    let carpeta = estado.workspace_abierto()?;
    Ok(rama_actual_workspace(estado, &carpeta)?
        .rama
        .eq_ignore_ascii_case(rama.trim().trim_end_matches('/'))
        && !ramas::cambios_pendientes(estado, &carpeta)?.is_empty())
}

/// Se pregunta al servidor y no a la copia local, que puede ir atrasada.
fn esta_vacia(estado: &AppState, rama: &str) -> Resultado<bool> {
    let yo = estado.exigir_permiso("cambiar_estado")?;
    let repo = estado.repo_abierto()?;
    let rama = rama.trim().trim_end_matches('/');
    let envios = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?
        .changesets_de_rama(&repo.repo, rama)?
        .unwrap_or_default();
    if envios.is_empty() {
        return Ok(true);
    }
    let uniones = Comando::cm()
        .args(["find", "merge"])
        .arg(format!(
            "where dstbranch='br:{rama}' on repository '{}@{}@unity'",
            repo.repo, repo.org
        ))
        .args(["--format={dstchangeset}|{type}|{srcbranch}", "--nototal"])
        .exigir_exito(estado)?;
    Ok(!tiene_trabajo_propio(rama, &envios, &uniones))
}

/// Hay trabajo propio si algún envío no es una unión, o si es una unión que viene de una subtarea
/// (su rama cuelga de esta). Traer de dev, del padre o de otra tarea no cuenta, ni devolver lo traído.
///
/// `uniones`: una por línea, `{dstchangeset}|{type}|{srcbranch}`.
fn tiene_trabajo_propio(rama: &str, envios: &[Changeset], uniones: &str) -> bool {
    let hijas = format!("{}/", rama.to_lowercase());
    let uniones: Vec<(i64, bool)> = uniones
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '|').map(str::trim);
            let destino = p.next()?.parse().ok()?;
            let resta = p.next()?.to_lowercase().contains("subtractive");
            let origen = p.next()?.trim_start_matches("br:").to_lowercase();
            Some((destino, !resta && origen.starts_with(&hijas)))
        })
        .collect();
    let deshecho = envios
        .iter()
        .filter(|e| {
            e.comment
                .as_deref()
                .is_some_and(|c| c.starts_with(DESHIZO_PROGRESO))
        })
        .map(|e| e.changeset_id)
        .max()
        .unwrap_or(0);
    envios
        .iter()
        .filter(|e| e.changeset_id > deshecho)
        .any(|e| {
            let mut suyas = uniones
                .iter()
                .filter(|(d, _)| *d == e.changeset_id)
                .peekable();
            suyas.peek().is_none() || suyas.any(|(_, de_subtarea)| *de_subtarea)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::modelo::TipoTarea;

    const RAMA: &str = "/main/dev/T-101-salto";

    fn envio(id: i64, comentario: &str) -> Changeset {
        Changeset {
            changeset_id: id,
            owner: String::new(),
            date: String::new(),
            comment: Some(comentario.into()),
            parent_changeset_id: None,
        }
    }

    fn nueva(id: &str) -> Tarea {
        Tarea::nueva(id, "Salto", TipoTarea::Scripting, "a@b.co", "2026-12-31")
    }

    fn con_tarea(en: EstadoTarea, rama: Option<&str>) -> AppState {
        let estado = AppState::default();
        estado.abrir_proyecto(Db::en_memoria().unwrap());
        let mut t = nueva("T-101");
        t.estado = en;
        t.rama_asociada = rama.map(String::from);
        estado
            .con_db(|db| db_tareas::insertar(db.conexion(), &t))
            .unwrap();
        estado
    }

    #[test]
    fn cuenta_solo_el_trabajo_propio() {
        let si = |envios: &[i64], uniones: &str| {
            let e: Vec<_> = envios.iter().map(|i| envio(*i, "x")).collect();
            tiene_trabajo_propio(RAMA, &e, uniones)
        };
        assert!(!si(&[], ""));
        assert!(si(&[5], ""));
        // Traer de dev, de la tarea general o de otra tarea no cuenta.
        assert!(!si(&[5], "5|merge|br:/main/dev\r\n"));
        assert!(!si(&[5], "5|merge|/main\n"));
        assert!(!si(
            &[5, 6],
            "5|merge|/main/dev\n6|cherrypick|/main/dev/T-102-otra\n"
        ));
        assert!(!si(
            &[5, 6],
            "5|cherrypick|/main/dev/T-102\n6|cherrypicksubtractive|/main/dev/T-102\n"
        ));
        // Una rama con el mismo comienzo no es una subtarea.
        assert!(!si(&[5], "5|merge|/main/dev/T-101-salto-doble\n"));
        // Un envío propio además de lo traído, o lo unido desde una subtarea, sí.
        assert!(si(&[5, 6], "5|merge|/main/dev\n"));
        assert!(si(&[5], "5|merge|br:/main/dev/t-101-SALTO/T-101-1\n"));
        // Uniones de otros envíos no afectan.
        assert!(si(&[5], "9|merge|/main/dev\n"));
    }

    #[test]
    fn lo_deshecho_al_borrar_el_progreso_no_cuenta() {
        let deshecho = format!("{DESHIZO_PROGRESO}T-101");
        let mut e = vec![envio(5, "Salto"), envio(6, &deshecho)];
        assert!(!tiene_trabajo_propio(RAMA, &e, ""));
        e.push(envio(7, "Otra vez"));
        assert!(tiene_trabajo_propio(RAMA, &e, ""));
    }

    #[test]
    fn sin_conexion_no_frena() {
        let estado = con_tarea(EstadoTarea::EnProduccion, Some(RAMA));
        assert!(esta_vacia(&estado, RAMA).is_err());
        assert!(exigir_lista_para_revision(&estado, "T-101").is_ok());
    }

    #[test]
    fn sin_rama_esta_vacia_salvo_reaperturas_y_generales() {
        let estado = con_tarea(EstadoTarea::EnProduccion, None);
        let error = exigir_lista_para_revision(&estado, " T-101 ").unwrap_err();
        assert!(error.to_string().contains("está vacía"), "{error}");
        for otro in [EstadoTarea::EnRevision, EstadoTarea::Terminada] {
            assert!(exigir_lista_para_revision(&con_tarea(otro, None), "T-101").is_ok());
        }
        estado
            .con_db(|db| {
                let mut hija = nueva("T-101-1");
                hija.tarea_padre_id = Some("T-101".into());
                db_tareas::insertar(db.conexion(), &hija)
            })
            .unwrap();
        assert!(exigir_lista_para_revision(&estado, "T-101").is_ok());
    }
}
