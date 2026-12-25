//! Cambios guardados para después: los cambios sin enviar de una tarea, en un shelve de Unity VC.
//!
//! El shelve no entra en la rama. Se reconoce por su comentario (`BranchBoard:<tarea> <rama>`) y solo se
//! miran los de la propia cuenta, así que no hace falta guardar nada en la base.
use std::path::Path;

use serde::Serialize;

use crate::cm::lectura::rama_actual_workspace;
use crate::cm::Comando;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::ramas;

const MARCA: &str = "BranchBoard:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CambiosGuardados {
    pub shelve: i64,
    pub tarea_id: String,
    pub fecha: String,
    pub archivos: Vec<String>,
    #[serde(skip)]
    base: i64,
    #[serde(skip)]
    rama: String,
}

fn interpretar(salida: &str) -> Vec<CambiosGuardados> {
    salida
        .lines()
        .filter_map(|l| {
            let mut p = l.trim().splitn(4, '|');
            let (shelve, base, fecha) = (p.next()?, p.next()?, p.next()?);
            let (tarea, rama) = p.next()?.strip_prefix(MARCA)?.split_once(' ')?;
            Some(CambiosGuardados {
                shelve: shelve.parse().ok()?,
                tarea_id: tarea.to_string(),
                fecha: fecha.to_string(),
                archivos: Vec::new(),
                base: base.parse().ok()?,
                rama: rama.trim().to_string(),
            })
        })
        .collect()
}

/// Los guardados de esta cuenta, sin sus archivos; `tarea_id` los limita a una tarea y su rama actual.
fn buscar(estado: &AppState, carpeta: &Path) -> Resultado<Vec<CambiosGuardados>> {
    let salida = Comando::cm()
        .args(["find", "shelve"])
        .arg(format!("where owner='me' and comment like '{MARCA}%'"))
        .args([
            "--format={shelveid}|{parent}|{date}|{comment}",
            "--dateformat=yyyy-MM-ddTHH:mm:ss",
            "--nototal",
        ])
        .en(carpeta)
        .exigir_exito(estado)?;
    let todos = interpretar(&salida);
    // Otro proyecto del mismo repositorio puede tener el mismo id: la rama también tiene que coincidir.
    estado.con_db(|db| {
        Ok(todos
            .into_iter()
            .filter(|g| {
                crate::db::tareas::obtener(db.conexion(), &g.tarea_id).is_ok_and(|t| {
                    t.rama_asociada
                        .is_some_and(|r| r.eq_ignore_ascii_case(&g.rama))
                })
            })
            .collect())
    })
}

pub fn listar_en(estado: &AppState) -> Resultado<Vec<CambiosGuardados>> {
    estado.exigir_permiso("cambios_guardados")?;
    let carpeta = estado.workspace_abierto()?;
    let mut lista = buscar(estado, &carpeta)?;
    for g in &mut lista {
        g.archivos = ramas::contenido_de_shelve(estado, &carpeta, g.shelve)?
            .into_iter()
            .map(|(_, r)| r)
            .collect();
    }
    Ok(lista)
}

/// Cuántos guardados tiene `tarea_id` (sin permiso ni archivos: lo usa el paso a revisión).
pub fn cuantos(estado: &AppState, tarea_id: &str) -> Resultado<usize> {
    let carpeta = estado.workspace_abierto()?;
    Ok(buscar(estado, &carpeta)?
        .iter()
        .filter(|g| g.tarea_id == tarea_id.trim())
        .count())
}

fn exclusivo<T>(estado: &AppState, f: impl FnOnce() -> Resultado<T>) -> Resultado<T> {
    let _mutacion = estado
        .iniciar_cambio_workspace()
        .ok_or_else(|| Error::Validacion("Ya hay una operación de cambios en curso".into()))?;
    let _operacion = estado.iniciar_operacion();
    f()
}

/// Tamaño y fecha de cada ruta, para notar si algo cambió mientras se guardaba.
fn foto(carpeta: &Path, rutas: &[String]) -> Vec<Option<(u64, std::time::SystemTime)>> {
    rutas
        .iter()
        .map(|r| {
            let m = std::fs::symlink_metadata(carpeta.join(r)).ok()?;
            m.is_file().then(|| Some((m.len(), m.modified().ok()?)))?
        })
        .collect()
}

/// Tarea dueña de la rama (una "En espera" usa la de su padre) y esa rama, si la persona puede tocarla.
fn duena(estado: &AppState, tarea_id: &str) -> Resultado<(String, String)> {
    let yo = estado.exigir_permiso("cambios_guardados")?;
    estado.con_db(|db| {
        let c = db.conexion();
        let rama = crate::descarte_pendientes::autorizar(c, &yo.email, yo.rol, tarea_id.trim())?;
        let tarea = crate::db::tareas::obtener(c, tarea_id.trim())?;
        let id = match (tarea.rama_asociada, tarea.tarea_padre_id) {
            (None, Some(padre)) => padre,
            _ => tarea.id,
        };
        Ok((id, rama))
    })
}

/// Si `ruta` tiene en la carpeta el mismo contenido que en el envío `cs`: solo cambió su fecha.
fn igual_que_en_la_rama(estado: &AppState, carpeta: &Path, ruta: &str, cs: i64) -> bool {
    let Ok(local) = ramas::validar_ruta_relativa_workspace(carpeta, ruta) else {
        return false;
    };
    let copia = std::env::temp_dir().join(format!("branchboard-{}-{cs}.tmp", std::process::id()));
    let bajado = Comando::cm()
        .args(["getfile", &format!("serverpath:/{ruta}#cs:{cs}")])
        .args([&format!("--file={}", copia.display()), "--raw"])
        .en(carpeta)
        .exigir_exito(estado);
    let igual = bajado.is_ok()
        && matches!((std::fs::read(&local), std::fs::read(&copia)), (Ok(a), Ok(b)) if a == b);
    let _ = std::fs::remove_file(&copia);
    igual
}

/// Guarda los cambios sin enviar de la carpeta y la deja limpia, en la misma rama.
pub fn guardar_en(estado: &AppState, tarea_id: &str) -> Resultado<CambiosGuardados> {
    estado.exigir_permiso("guardar_cambios")?;
    let carpeta = estado.workspace_abierto()?;
    let (tarea_id, rama) = duena(estado, tarea_id)?;
    exclusivo(estado, || {
        if !rama_actual_workspace(estado, &carpeta)?
            .rama
            .eq_ignore_ascii_case(&rama)
        {
            return Err(Error::Validacion(
                "Tu carpeta del proyecto no está en la rama de esta tarea".into(),
            ));
        }
        let rutas = ramas::cambios_pendientes(estado, &carpeta)?;
        if rutas.is_empty() {
            return Err(Error::Validacion("No hay cambios sin enviar".into()));
        }
        let antes = foto(&carpeta, &rutas);
        let salida = Comando::cm()
            .args(["shelveset", "create", "--all"])
            .arg(format!("-c={MARCA}{tarea_id} {rama}"))
            .en(&carpeta)
            .exigir_exito(estado)?;
        let sh = ramas::shelve_creado(&salida)
            .ok_or_else(|| Error::Cm("no se supo qué shelve se creó".into()))?;

        // Nada se quita de la carpeta sin comprobar que quedó guardado.
        let contenido = ramas::contenido_de_shelve(estado, &carpeta, sh)?;
        let dentro: Vec<String> = contenido
            .iter()
            .map(|(_, r)| ramas::normalizar_ruta_status(r))
            .collect();
        // Un shelve no incluye los que solo cambiaron de fecha. No se sueltan antes con
        // `cm undo --unchanged`: también desharía los movidos y los recuperados de otro shelve.
        let cs = rama_actual_workspace(estado, &carpeta)?.changeset;
        let ahora = ramas::cambios_pendientes(estado, &carpeta)?;
        let completo = ahora
            .iter()
            .filter(|r| !dentro.contains(&ramas::normalizar_ruta_status(r)))
            .all(|r| cs.is_some_and(|cs| igual_que_en_la_rama(estado, &carpeta, r, cs)));
        if completo && contenido.is_empty() {
            let _ = ramas::borrar_shelve(estado, &carpeta, sh);
            return Err(Error::Validacion(
                "No hay cambios que guardar: los archivos son iguales a los de la rama".into(),
            ));
        }
        if !completo || foto(&carpeta, &rutas) != antes {
            let _ = ramas::borrar_shelve(estado, &carpeta, sh);
            return Err(Error::Validacion(
                "Los archivos cambiaron mientras se guardaban. No se tocó nada: vuelve a intentarlo"
                    .into(),
            ));
        }
        Comando::cm()
            .args(["undo", ".", "-r"])
            .en(&carpeta)
            .exigir_exito(estado)?;
        // `cm undo` deja en disco los nuevos, ya sin control: están en el shelve, así que se quitan.
        quitar_agregados(&carpeta, &contenido)?;
        let base = rama_actual_workspace(estado, &carpeta)?.changeset;
        Ok(CambiosGuardados {
            shelve: sh,
            tarea_id: tarea_id.clone(),
            fecha: crate::modelo::ahora_local_segundo(),
            archivos: contenido.into_iter().map(|(_, r)| r).collect(),
            base: base.unwrap_or_default(),
            rama: rama.clone(),
        })
    })
}

/// Borra del disco los archivos agregados del shelve y las carpetas agregadas que queden vacías.
fn quitar_agregados(carpeta: &Path, contenido: &[(String, String)]) -> Resultado<()> {
    let mut rutas: Vec<&String> = contenido
        .iter()
        .filter(|(tipo, _)| tipo == "A")
        .map(|(_, r)| r)
        .collect();
    rutas.sort_by_key(|r| std::cmp::Reverse(r.len()));
    for r in rutas {
        let ruta = ramas::validar_ruta_relativa_workspace(carpeta, r)?;
        match std::fs::symlink_metadata(&ruta) {
            Ok(m) if m.is_dir() => {
                // Con algo privado dentro no está vacía: se queda.
                let _ = std::fs::remove_dir(&ruta);
            }
            Ok(_) => std::fs::remove_file(&ruta)?,
            Err(_) => {}
        }
    }
    Ok(())
}

/// El guardado `sh` de `tarea_id`; solo así se acepta un número que viene de la pantalla.
fn exigir_guardado(
    estado: &AppState,
    carpeta: &Path,
    tarea_id: &str,
    sh: i64,
) -> Resultado<CambiosGuardados> {
    buscar(estado, carpeta)?
        .into_iter()
        .find(|g| g.shelve == sh && g.tarea_id == tarea_id.trim())
        .ok_or_else(|| Error::NoEncontrado("esos cambios guardados".into()))
}

/// Cambia la carpeta a la rama de la tarea si hace falta y pone los cambios guardados, sin enviar. El
/// guardado se borra solo después de comprobar que están todos.
pub fn recuperar_en(estado: &AppState, tarea_id: &str, sh: i64) -> Resultado<String> {
    estado.exigir_permiso("recuperar_cambios")?;
    let carpeta = estado.workspace_abierto()?;
    let (tarea_id, rama) = duena(estado, tarea_id)?;
    exclusivo(estado, || {
        let guardado = exigir_guardado(estado, &carpeta, &tarea_id, sh)?;
        let pendientes = ramas::cambios_pendientes(estado, &carpeta)?;
        if !pendientes.is_empty() {
            return Err(Error::CambiosSinEnviar(pendientes.len()));
        }
        let mut actual = rama_actual_workspace(estado, &carpeta)?;
        if !actual.rama.eq_ignore_ascii_case(&rama) {
            actual = ramas::cambiar_a_rama(estado, &carpeta, &rama)?;
        }
        let contenido = ramas::contenido_de_shelve(estado, &carpeta, sh)?;
        let rutas: Vec<String> = contenido.iter().map(|(_, r)| r.clone()).collect();
        let mut choques = match actual.changeset {
            Some(cs) if cs != guardado.base => ramas::rutas_que_chocan(
                &rutas,
                &ramas::diff_de_envios(estado, &carpeta, guardado.base, cs)?,
            ),
            _ => Vec::new(),
        };
        for (tipo, r) in &contenido {
            let ruta = ramas::validar_ruta_relativa_workspace(&carpeta, r)?;
            if tipo == "A" && ruta.is_file() {
                choques.push(r.clone());
            }
        }
        if !choques.is_empty() {
            choques.dedup();
            return Err(Error::Validacion(format!(
                "No se pueden recuperar: estos archivos cambiaron desde que los guardaste: {}. Siguen guardados",
                ramas::resumir(&choques)
            )));
        }
        if let Err(e) = ramas::aplicar_shelve(estado, &carpeta, sh, &rutas) {
            // La carpeta estaba limpia: deshacer solo quita lo que alcanzó a ponerse.
            let _ = Comando::cm()
                .args(["undo", ".", "-r"])
                .en(&carpeta)
                .exigir_exito(estado);
            let _ = quitar_agregados(&carpeta, &contenido);
            return Err(Error::Cm(format!(
                "no se pudieron recuperar tus cambios. Siguen guardados. {e}"
            )));
        }
        // Si no se pudo borrar, los cambios ya están en la carpeta: no es un fallo de la recuperación.
        let _ = ramas::borrar_shelve(estado, &carpeta, sh);
        Ok(rama.clone())
    })
}

/// Borra un guardado sin recuperarlo.
pub fn descartar_en(estado: &AppState, tarea_id: &str, sh: i64) -> Resultado<()> {
    estado.exigir_permiso("descartar_guardados")?;
    let carpeta = estado.workspace_abierto()?;
    exclusivo(estado, || {
        exigir_guardado(estado, &carpeta, tarea_id, sh)?;
        ramas::borrar_shelve(estado, &carpeta, sh)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpreta_solo_los_guardados_de_branchboard() {
        let g = interpretar(
            "35|579|2026-12-24T21:42:58|BranchBoard:T-9 /main/dev/zz-a\r\n\
             21|579|2026-12-24T21:17:05|Shelve creado como parte de la operación\n\
             x|1|f|BranchBoard:T-1 /main/dev/a\n36|1|f|BranchBoard:T-1\n",
        );
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].shelve, g[0].base), (35, 579));
        assert_eq!(
            (g[0].tarea_id.as_str(), g[0].rama.as_str()),
            ("T-9", "/main/dev/zz-a")
        );
    }

    #[test]
    fn quitar_agregados_no_toca_lo_demas() {
        let d = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(d.path().join("dir/sub")).unwrap();
        for f in ["dir/sub/d.txt", "dir/privado.txt", "cambiado.txt"] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        let c = |t: &str, r: &str| (t.to_string(), r.to_string());
        let lista = [
            c("A", "dir"),
            c("A", "dir/sub"),
            c("A", "dir/sub/d.txt"),
            c("C", "cambiado.txt"),
        ];
        quitar_agregados(d.path(), &lista).unwrap();
        assert!(!d.path().join("dir/sub").exists());
        assert!(d.path().join("dir/privado.txt").exists());
        assert!(d.path().join("cambiado.txt").exists());
        assert!(quitar_agregados(d.path(), &[c("A", "../fuera.txt")]).is_err());
    }
}
