//! Estado compartido de la app, registrado en Tauri (`State<AppState>`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::db::Db;
use crate::error::{Error, Resultado};
use crate::identidad::acceso::RepoUnityVc;
use crate::identidad::permisos::{self, Acceso, UsuarioActual};
use crate::modelo::normalizar_email;

/// Cuánto espera una acción del usuario (descartar pendientes, eliminar check-in) a que
/// termine la revisión de Unity VC en curso antes de rendirse (#298).
pub const ESPERA_MAXIMA_REVISION: Duration = Duration::from_secs(30);
/// Cada cuánto se vuelve a mirar si la revisión ya terminó.
const INTERVALO_ESPERA_REVISION: Duration = Duration::from_millis(100);

#[derive(Debug, Default)]
pub struct AppState {
    cambiando_workspace: AtomicBool,
    pub(crate) planes_descarte:
        Mutex<std::collections::HashMap<String, crate::descarte_pendientes::PlanGuardado>>,
    /// Cuántas operaciones que modifican datos hay corriendo. Las consultas
    /// conocidas de Unity VC y WARP no bloquean el cierre de la app.
    operaciones_en_curso: AtomicUsize,
    /// `true` mientras se escanea `ops/`: dos escaneos a la vez no tienen sentido.
    sincronizando: AtomicBool,
    /// `true` mientras corre el polling en Unity VC: evita revisiones duplicadas.
    en_polling: AtomicBool,
    /// Base de datos del proyecto abierto; `None` mientras no se entra a ninguno.
    db: Mutex<Option<Db>>,
    /// Carpeta del workspace de Unity VC del proyecto abierto; `None` si no hay proyecto.
    workspace: Mutex<Option<PathBuf>>,
    /// Repositorio (`Proyecto/Repo` y `org`) de Unity VC Cloud del proyecto abierto.
    repo: Mutex<Option<RepoUnityVc>>,
    /// Correo de quien usa la app (`cm whoami`); `None` sin sesión de Unity VC.
    usuario: Mutex<Option<String>>,
}

impl AppState {
    /// Guarda quién usa la app (el correo de `cm whoami`), o `None` al cerrar sesión.
    pub fn fijar_usuario(&self, email: Option<&str>) {
        *self.usuario.lock().unwrap_or_else(|e| e.into_inner()) = email.map(normalizar_email);
    }

    /// Correo actual de `cm whoami` guardado en memoria, si hay sesión (#124).
    pub fn usuario_actual(&self) -> Option<String> {
        self.usuario
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Primera línea de todo comando que depende del rol: devuelve quién lo usa
    /// si su rol (el de la tabla `usuarios`, copia de `miembros` del servidor) puede usar `comando` según la tabla
    /// `identidad::permisos::PERMISOS`; si no, `sin_permiso`.
    pub fn exigir_permiso(&self, comando: &str) -> Resultado<UsuarioActual> {
        match permisos::acceso(comando) {
            Some(Acceso::Roles(_)) => {}
            Some(Acceso::Libre) => {
                return Err(Error::Interno(format!(
                    "`{comando}` es libre: no lleva chequeo de rol"
                )))
            }
            None => return Err(Error::SinPermiso),
        }
        let email = self
            .usuario
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(Error::SinSesionUnityVc)?;
        let usuario = self.con_db(|db| permisos::usuario_actual(db.conexion(), &email))?;
        permisos::exigir(comando, &usuario)?;
        Ok(usuario)
    }

    /// Deja abierta la base de datos del proyecto al que se entró.
    pub fn abrir_proyecto(&self, db: Db) {
        *self.db.lock().unwrap_or_else(|e| e.into_inner()) = Some(db);
    }

    /// Guarda la carpeta del workspace local y el repositorio de Unity VC Cloud
    /// del proyecto abierto.
    pub fn fijar_workspace(&self, workspace: Option<PathBuf>, repo: Option<RepoUnityVc>) {
        *self.workspace.lock().unwrap_or_else(|e| e.into_inner()) = workspace;
        *self.repo.lock().unwrap_or_else(|e| e.into_inner()) = repo;
    }

    /// Carpeta del workspace de Unity VC del proyecto abierto.
    pub fn workspace_abierto(&self) -> Resultado<PathBuf> {
        self.workspace
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| Error::Validacion("El proyecto abierto no tiene workspace local".into()))
    }

    /// Repositorio (`Proyecto/Repo` y `org`) de Unity VC Cloud del proyecto abierto.
    pub fn repo_abierto(&self) -> Resultado<RepoUnityVc> {
        self.repo
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                Error::Validacion(
                    "El proyecto abierto no tiene repositorio de Unity VC Cloud".into(),
                )
            })
    }

    /// Cierra el proyecto abierto (al cambiar de proyecto o cerrar sesión).
    pub fn cerrar_proyecto(&self) {
        *self.db.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.workspace.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.repo.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Corre `f` con la base de datos del proyecto abierto.
    pub fn con_db<T>(&self, f: impl FnOnce(&mut Db) -> Resultado<T>) -> Resultado<T> {
        let mut guarda = self.db.lock().unwrap_or_else(|e| e.into_inner());
        match guarda.as_mut() {
            Some(db) => f(db),
            None => Err(Error::Validacion("No hay ningún proyecto abierto".into())),
        }
    }

    pub fn hay_operacion_en_curso(&self) -> bool {
        self.operaciones_en_curso.load(Ordering::SeqCst) > 0
    }

    /// Marca una operación como iniciada. Termina sola cuando se suelta la guarda,
    /// también si la operación falla.
    pub fn iniciar_operacion(&self) -> GuardaOperacion<'_> {
        self.operaciones_en_curso.fetch_add(1, Ordering::SeqCst);
        GuardaOperacion { estado: self }
    }

    /// Marca que empezó un escaneo de `ops/`; `None` si ya hay uno corriendo.
    /// Termina solo cuando se suelta la guarda.
    pub fn iniciar_sincronizacion(&self) -> Option<GuardaSincronizacion<'_>> {
        self.sincronizando
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| GuardaSincronizacion { estado: self })
    }

    /// Marca que empezó una revisión de Unity VC (#104); `None` si ya hay una en curso.
    pub fn iniciar_polling(&self) -> Option<GuardaPolling<'_>> {
        self.en_polling
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| GuardaPolling { estado: self })
    }

    /// Como [`iniciar_polling`](Self::iniciar_polling), pero si hay una revisión en curso
    /// espera a que termine (hasta `maximo`) en vez de fallar en el acto (#298). Lo usan las
    /// acciones que el usuario confirma a mano: la revisión se dispara cada 15 s y al volver
    /// el foco a la ventana, así que chocar con ella es lo normal. La exclusión no cambia: la
    /// acción nunca corre a la vez que una revisión, y el polling automático se salta su turno
    /// mientras la acción tiene la guarda. `None` si se agotó la espera.
    pub fn esperar_polling(&self, maximo: Duration) -> Option<GuardaPolling<'_>> {
        let inicio = Instant::now();
        loop {
            if let Some(guarda) = self.iniciar_polling() {
                return Some(guarda);
            }
            let transcurrido = inicio.elapsed();
            if transcurrido >= maximo {
                return None;
            }
            std::thread::sleep(INTERVALO_ESPERA_REVISION.min(maximo - transcurrido));
        }
    }

    #[cfg(test)]
    pub fn polling_en_curso(&self) -> bool {
        self.en_polling.load(Ordering::SeqCst)
    }

    pub fn iniciar_cambio_workspace(&self) -> Option<GuardaCambioWorkspace<'_>> {
        self.cambiando_workspace
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| GuardaCambioWorkspace { estado: self })
    }
}

pub struct GuardaCambioWorkspace<'a> {
    estado: &'a AppState,
}
impl Drop for GuardaCambioWorkspace<'_> {
    fn drop(&mut self) {
        self.estado
            .cambiando_workspace
            .store(false, Ordering::SeqCst);
    }
}

/// Mientras exista, hay una revisión de Unity VC en curso.
pub struct GuardaPolling<'a> {
    estado: &'a AppState,
}

impl Drop for GuardaPolling<'_> {
    fn drop(&mut self) {
        self.estado.en_polling.store(false, Ordering::SeqCst);
    }
}

/// Mientras exista, hay un escaneo de `ops/` en curso.
pub struct GuardaSincronizacion<'a> {
    estado: &'a AppState,
}

impl Drop for GuardaSincronizacion<'_> {
    fn drop(&mut self) {
        self.estado.sincronizando.store(false, Ordering::SeqCst);
    }
}

pub struct GuardaOperacion<'a> {
    estado: &'a AppState,
}

impl Drop for GuardaOperacion<'_> {
    fn drop(&mut self) {
        self.estado
            .operaciones_en_curso
            .fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_solo_escaneo_de_ops_a_la_vez() {
        let estado = AppState::default();
        let primera = estado.iniciar_sincronizacion();
        assert!(primera.is_some());
        assert!(estado.iniciar_sincronizacion().is_none(), "ya hay uno");
        drop(primera);
        assert!(
            estado.iniciar_sincronizacion().is_some(),
            "al terminar se puede otra vez"
        );
    }

    #[test]
    fn esperar_polling_espera_a_que_termine_la_revision() {
        let estado = AppState::default();
        let revision = estado.iniciar_polling().unwrap();
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(revision);
            });
            let inicio = Instant::now();
            let guarda = estado.esperar_polling(Duration::from_secs(5));
            assert!(guarda.is_some(), "toma el turno cuando la revisión termina");
            assert!(inicio.elapsed() >= Duration::from_millis(250), "esperó");
            assert!(
                estado.iniciar_polling().is_none(),
                "mientras la acción tiene la guarda, el polling se salta su turno"
            );
        });
        assert!(estado.iniciar_polling().is_some(), "la guarda se suelta");
    }

    #[test]
    fn esperar_polling_se_rinde_si_la_revision_no_termina() {
        let estado = AppState::default();
        let _revision = estado.iniciar_polling().unwrap();
        let inicio = Instant::now();
        assert!(estado.esperar_polling(Duration::from_millis(200)).is_none());
        assert!(inicio.elapsed() >= Duration::from_millis(200));
        assert!(inicio.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn esperar_polling_sin_revision_entra_en_el_acto() {
        let estado = AppState::default();
        let inicio = Instant::now();
        assert!(estado.esperar_polling(Duration::from_secs(5)).is_some());
        assert!(inicio.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn con_db_exige_un_proyecto_abierto() {
        let estado = AppState::default();
        assert!(estado.con_db(|db| db.version()).is_err());
        estado.abrir_proyecto(Db::en_memoria().unwrap());
        assert_eq!(
            estado.con_db(|db| db.version()).unwrap(),
            crate::db::VERSION_ESQUEMA
        );
        estado.cerrar_proyecto();
        assert!(estado.con_db(|db| db.version()).is_err());
    }

    #[test]
    fn la_guarda_cuenta_y_descuenta() {
        let estado = AppState::default();
        assert!(!estado.hay_operacion_en_curso());
        {
            let _a = estado.iniciar_operacion();
            let _b = estado.iniciar_operacion();
            assert!(estado.hay_operacion_en_curso());
        }
        assert!(!estado.hay_operacion_en_curso());
    }

    #[test]
    fn exigir_permiso_de_punta_a_punta() {
        use crate::db::{carpeta_proyecto, usuarios};
        use crate::modelo::Rol;

        let datos = tempfile::tempdir().unwrap();
        let carpeta = carpeta_proyecto(datos.path(), "VirusTF").unwrap();
        let db = Db::abrir(&carpeta).unwrap();
        for (email, rol) in [
            ("admin@virustf.dev", Rol::Administrador),
            ("tester@virustf.dev", Rol::Tester),
        ] {
            usuarios::insertar(
                db.conexion(),
                &usuarios::Usuario {
                    email: email.into(),
                    nombre: "N".into(),
                    apellido: "A".into(),
                    rol,
                    fecha_alta: "2026-11-10".into(),
                },
            )
            .unwrap();
        }

        let estado = AppState::default();
        let codigo = |r: Resultado<UsuarioActual>| r.unwrap_err().codigo();
        // Sin proyecto abierto o sin sesión.
        estado.fijar_usuario(Some("admin@virustf.dev"));
        assert_eq!(
            codigo(estado.exigir_permiso("restaurar_backup")),
            "validacion"
        );
        estado.abrir_proyecto(db);
        estado.fijar_usuario(None);
        assert_eq!(
            codigo(estado.exigir_permiso("restaurar_backup")),
            "sin_sesion_unity_vc"
        );

        estado.fijar_usuario(Some("Admin@VirusTF.dev"));
        let yo = estado.exigir_permiso("restaurar_backup").unwrap();
        assert_eq!(
            (yo.email.as_str(), yo.rol),
            ("admin@virustf.dev", Rol::Administrador)
        );

        estado.fijar_usuario(Some("tester@virustf.dev"));
        assert_eq!(
            codigo(estado.exigir_permiso("restaurar_backup")),
            "sin_permiso"
        );
        assert_eq!(
            codigo(estado.exigir_permiso("comando_inventado")),
            "sin_permiso"
        );
        assert_eq!(codigo(estado.exigir_permiso("ping")), "interno");
    }
}
