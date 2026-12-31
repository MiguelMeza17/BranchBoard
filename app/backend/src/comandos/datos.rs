//! Copias de seguridad de la base de datos (apartado "Restaurar backup" de Ajustes).
//! Ambos comandos son **exclusivos del Administrador** (ver `identidad::permisos`).

use std::path::PathBuf;

use tauri::State;

use crate::db::{backups, usuarios, Db};
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::Rol;
use crate::supabase::proyectos::proyecto_guardado;

pub use crate::db::backups::{Backup, ListaBackups};

pub(crate) fn carpeta_abierta(estado: &AppState) -> Resultado<PathBuf> {
    estado.con_db(|db| {
        db.carpeta().map(|c| c.to_path_buf()).ok_or_else(|| {
            Error::Validacion("El proyecto abierto no tiene carpeta de datos".into())
        })
    })
}

/// La base en uso ("Actual") y las copias disponibles.
#[tauri::command]
pub fn listar_backups(estado: State<'_, AppState>) -> Resultado<ListaBackups> {
    estado.exigir_permiso("listar_backups")?;
    backups::lista(&carpeta_abierta(&estado)?)
}

/// Guarda la base actual como una copia más y pone en su lugar la copia `nombre`.
// Copia archivos que pueden ser grandes: corre en un hilo aparte para no congelar la ventana.
#[tauri::command(async)]
pub fn restaurar_backup(
    app: tauri::AppHandle,
    estado: State<'_, AppState>,
    nombre: String,
) -> Resultado<Backup> {
    let copia = restaurar_backup_en(&estado, &nombre)?;
    // Una copia puede traer las filas renumeradas: los avisos vuelven a marcar su punto de partida.
    let _ = super::avisos::olvidar_vistos(&app);
    Ok(copia)
}

fn exigir_sin_servidor(db: &Db) -> Resultado<()> {
    if proyecto_guardado(db.conexion())?.is_some() {
        return Err(Error::Validacion(
            "Los datos de este proyecto están en el servidor: una copia de este equipo no los reemplaza."
                .into(),
        ));
    }
    Ok(())
}

/// Versión sin envoltorio Tauri de [`restaurar_backup`].
///
/// Solo en proyectos que no están en el servidor. Con servidor se perdería lo que espera en la bandeja
/// de salida, y al volver a aplicar los eventos posteriores a la copia se descartarían los de quien ya
/// no está en el equipo o cambió de rol: la base quedaría distinta a la de los demás.
pub fn restaurar_backup_en(estado: &AppState, nombre: &str) -> Resultado<Backup> {
    let yo = estado.exigir_permiso("restaurar_backup")?;
    let ocupado = || {
        Error::Validacion("Hay una operación en curso. Espera a que termine para restaurar.".into())
    };
    if estado.hay_operacion_en_curso() {
        return Err(ocupado());
    }
    // Una revisión a medias escribiría en la base restaurada lo que leyó de la anterior.
    let _sincronizacion = estado.iniciar_sincronizacion().ok_or_else(ocupado)?;
    let _polling = estado.iniciar_polling().ok_or_else(ocupado)?;
    let _operacion = estado.iniciar_operacion();
    estado.con_db_cerrada(exigir_sin_servidor, |carpeta| {
        backups::restaurar(carpeta, nombre, |copia| {
            exigir_sin_servidor(copia)?;
            let es_admin = usuarios::buscar(copia.conexion(), &yo.email)?
                .is_some_and(|u| u.rol == Rol::Administrador);
            if !es_admin {
                return Err(Error::Validacion(
                    "En esa copia no eres Administrador: al restaurarla perderías el acceso."
                        .into(),
                ));
            }
            Ok(())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::configuracion::{self, CLAVE_PROYECTO_SERVIDOR};

    const ADMIN: &str = "admin@virustf.dev";
    const HOY: &str = "2026-12-30";

    fn usuario(email: &str) -> usuarios::Usuario {
        usuarios::Usuario {
            email: email.into(),
            nombre: "N".into(),
            apellido: "A".into(),
            rol: Rol::Administrador,
            fecha_alta: HOY.into(),
        }
    }

    fn nombre_proyecto(estado: &AppState) -> Option<String> {
        estado
            .con_db(|db| configuracion::leer(db.conexion(), "nombre_proyecto"))
            .unwrap()
    }

    fn renombrar(estado: &AppState, nombre: &str) {
        estado
            .con_db(|db| {
                configuracion::guardar(db.conexion(), "nombre_proyecto", nombre, ADMIN, HOY)
            })
            .unwrap();
    }

    /// Proyecto abierto con una copia tomada cuando se llamaba "Viejo"; ahora se llama "Nuevo".
    fn proyecto(admin_en_la_copia: &str) -> (tempfile::TempDir, AppState, String) {
        let dir = tempfile::tempdir().unwrap();
        let carpeta = dir.path().join("VirusTF");
        let estado = AppState::default();
        estado.fijar_usuario(Some(ADMIN));
        let db = Db::abrir(&carpeta).unwrap();
        usuarios::insertar(db.conexion(), &usuario(admin_en_la_copia)).unwrap();
        estado.abrir_proyecto(db);
        estado.fijar_workspace(Some(dir.path().to_path_buf()), None);
        renombrar(&estado, "Viejo");
        let copia = backups::respaldar(&carpeta, None).unwrap().unwrap().id;
        if admin_en_la_copia != ADMIN {
            estado
                .con_db(|db| usuarios::insertar(db.conexion(), &usuario(ADMIN)))
                .unwrap();
        }
        renombrar(&estado, "Nuevo");
        (dir, estado, copia)
    }

    #[test]
    fn restaurar_vuelve_a_la_copia_y_conserva_el_workspace() {
        let (dir, estado, copia) = proyecto(ADMIN);
        restaurar_backup_en(&estado, &copia).unwrap();
        assert_eq!(nombre_proyecto(&estado).as_deref(), Some("Viejo"));
        assert_eq!(estado.workspace_abierto().unwrap(), dir.path());
        assert!(!estado.hay_operacion_en_curso());

        let guardada = backups::listar(&carpeta_abierta(&estado).unwrap()).unwrap();
        restaurar_backup_en(&estado, &guardada[0].id).unwrap();
        assert_eq!(nombre_proyecto(&estado).as_deref(), Some("Nuevo"));
    }

    #[test]
    fn con_el_proyecto_en_el_servidor_no_se_restaura() {
        let (_dir, estado, copia) = proyecto(ADMIN);
        estado
            .con_db(|db| {
                configuracion::guardar(db.conexion(), CLAVE_PROYECTO_SERVIDOR, "p1", ADMIN, HOY)
            })
            .unwrap();
        let e = restaurar_backup_en(&estado, &copia).unwrap_err();
        assert_eq!(e.codigo(), "validacion");
        assert_eq!(nombre_proyecto(&estado).as_deref(), Some("Nuevo"));
        let copias = backups::listar(&carpeta_abierta(&estado).unwrap()).unwrap();
        assert_eq!(copias.len(), 1, "no se toca nada");
    }

    #[test]
    fn no_se_restaura_si_se_pierde_el_acceso_o_hay_algo_en_curso() {
        let (_dir, estado, copia) = proyecto("otra@virustf.dev");
        assert!(restaurar_backup_en(&estado, &copia).is_err());
        assert_eq!(nombre_proyecto(&estado).as_deref(), Some("Nuevo"));

        let (_dir, estado, copia) = proyecto(ADMIN);
        let sincronizando = estado.iniciar_sincronizacion();
        assert!(restaurar_backup_en(&estado, &copia).is_err());
        drop(sincronizando);
        let polling = estado.iniciar_polling();
        assert!(restaurar_backup_en(&estado, &copia).is_err());
        drop(polling);
        assert!(restaurar_backup_en(&estado, &copia).is_ok());
    }
}
