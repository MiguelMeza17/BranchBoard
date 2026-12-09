//! Descartar cambios locales con selección confirmada y comprobación de contenido.
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::actividad_pendiente::ArchivoPendiente;
use crate::db::{self, tareas::Tarea};
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::{normalizar_email, Rol, TipoTarea};
use crate::tareas::PendientesRama;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivoObservado {
    pub archivo: ArchivoPendiente,
    pub huella: String,
    pub directorio: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observacion {
    pub rama: String,
    pub changeset: Option<i64>,
    pub archivos: Vec<ArchivoObservado>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanDescarte {
    pub id: String,
    pub tarea_id: String,
    pub rama: String,
    pub todos: bool,
    pub archivos: Vec<ArchivoPendiente>,
}
#[derive(Debug)]
pub struct PlanGuardado {
    pub plan: PlanDescarte,
    usuario: String,
    carpeta: Option<PathBuf>,
    workspace: PathBuf,
    repo: String,
    observacion: Observacion,
    creado: Instant,
}
#[derive(Debug, Serialize)]
pub struct ResultadoDescarte {
    pub pendientes: PendientesRama,
    pub error: Option<String>,
}
pub trait WorkspacePendientes {
    fn observar(&self) -> Resultado<Observacion>;
    fn descartar(&self, archivos: &[ArchivoPendiente]) -> Resultado<()>;
}

fn autorizar(c: &rusqlite::Connection, usuario: &str, rol: Rol, id: &str) -> Resultado<String> {
    let tarea = db::tareas::obtener(c, id)?;
    if tarea.eliminada || tarea.estado == crate::modelo::EstadoTarea::Terminada {
        return Err(Error::Validacion("La tarea no está activa".into()));
    }
    let duena: Tarea = if tarea.rama_asociada.is_none() && tarea.tipo == TipoTarea::SinDefinir {
        db::tareas::obtener(c, tarea.tarea_padre_id.as_deref().ok_or(Error::SinPermiso)?)?
    } else {
        tarea
    };
    if duena.eliminada
        || duena.estado == crate::modelo::EstadoTarea::Terminada
        || (!rol.es_lider_o_admin()
            && duena.asignado_a.as_deref().map(normalizar_email).as_deref()
                != Some(normalizar_email(usuario).as_str()))
    {
        return Err(Error::SinPermiso);
    }
    duena
        .rama_asociada
        .filter(|r| r.starts_with("/main/dev/"))
        .ok_or_else(|| Error::Validacion("Solo puedes descartar en la rama de una tarea".into()))
}

pub fn seleccionar(
    observacion: &Observacion,
    rama: &str,
    ruta: Option<&str>,
) -> Resultado<Vec<ArchivoPendiente>> {
    if !observacion.rama.eq_ignore_ascii_case(rama) {
        return Err(Error::Validacion(
            "El workspace no está en la rama de esta tarea. Abre su rama antes de descartar."
                .into(),
        ));
    }
    let archivos = if let Some(ruta) = ruta {
        let ruta = crate::actividad_pendiente::normalizar_ruta(ruta)?;
        let observado = observacion
            .archivos
            .iter()
            .find(|a| a.archivo.ruta == ruta)
            .ok_or_else(|| {
                Error::Validacion("Ese archivo ya no está pendiente. Actualiza la lista.".into())
            })?;
        if observado.directorio
            || observacion
                .archivos
                .iter()
                .any(|a| a.archivo.ruta.starts_with(&format!("{ruta}/")))
        {
            return Err(Error::Validacion("Para una carpeta, descarta sus archivos individualmente o utiliza Descartar todos.".into()));
        }
        vec![observado.archivo.clone()]
    } else {
        observacion
            .archivos
            .iter()
            .map(|a| a.archivo.clone())
            .collect()
    };
    for archivo in &archivos {
        crate::actividad_pendiente::normalizar_ruta(&archivo.ruta)?;
        if let Some(anterior) = &archivo.ruta_anterior {
            crate::actividad_pendiente::normalizar_ruta(anterior)?;
        }
    }
    if archivos.is_empty() {
        return Err(Error::Validacion(
            "No hay cambios locales pendientes para descartar".into(),
        ));
    }
    Ok(archivos)
}

fn comprobar_seleccion(
    antes: &Observacion,
    ahora: &Observacion,
    seleccion: &[ArchivoPendiente],
    todos: bool,
) -> Resultado<()> {
    if antes.rama != ahora.rama || antes.changeset != ahora.changeset || (todos && antes != ahora) {
        return Err(Error::Validacion(
            "Los cambios o la rama variaron. Vuelve a comprobarlos y confirma de nuevo.".into(),
        ));
    }
    for archivo in seleccion {
        let a = antes
            .archivos
            .iter()
            .find(|a| a.archivo.ruta == archivo.ruta);
        let b = ahora
            .archivos
            .iter()
            .find(|a| a.archivo.ruta == archivo.ruta);
        if a != b {
            return Err(Error::Validacion(
                "El archivo cambió desde que abriste la confirmación. Vuelve a comprobarlo.".into(),
            ));
        }
    }
    Ok(())
}

pub fn ejecutar_confirmado(
    workspace: &impl WorkspacePendientes,
    antes: &Observacion,
    seleccion: &[ArchivoPendiente],
    todos: bool,
    validar_contexto: impl FnOnce() -> Resultado<()>,
) -> Resultado<()> {
    comprobar_seleccion(antes, &workspace.observar()?, seleccion, todos)?;
    validar_contexto()?;
    workspace.descartar(seleccion)
}

fn ruta_local(raiz: &Path, ruta: &str) -> Resultado<PathBuf> {
    let ruta = crate::actividad_pendiente::normalizar_ruta(ruta)?;
    let mut local = raiz.to_path_buf();
    for segmento in ruta.split('/') {
        local.push(segmento);
        match std::fs::symlink_metadata(&local) {
            Ok(meta) => {
                #[cfg(windows)]
                let enlace = {
                    use std::os::windows::fs::MetadataExt;
                    meta.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let enlace = meta.file_type().is_symlink();
                if enlace {
                    return Err(Error::Validacion(
                        "No se pueden descartar rutas que atraviesan enlaces del sistema".into(),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(Error::Validacion(format!(
                    "No se pudo comprobar {ruta}: {e}"
                )))
            }
        }
    }
    Ok(local)
}

fn huella(ruta: &Path) -> Resultado<(String, bool)> {
    let meta = match std::fs::metadata(ruta) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(("ausente".into(), false)),
        Err(e) => {
            return Err(Error::Validacion(format!(
                "No se pudo leer el archivo: {e}"
            )))
        }
    };
    if meta.is_dir() {
        return Ok((format!("directorio:{:?}", meta.modified()), true));
    }
    if !meta.is_file() {
        return Err(Error::Validacion(
            "Solo se admiten archivos normales".into(),
        ));
    }
    let mut file = std::fs::File::open(ruta)
        .map_err(|e| Error::Validacion(format!("No se pudo leer el archivo: {e}")))?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|e| Error::Validacion(format!("No se pudo leer el archivo: {e}")))?;
        if n == 0 {
            break;
        }
        buffer[..n].hash(&mut hash);
    }
    let despues = file
        .metadata()
        .map_err(|e| Error::Validacion(e.to_string()))?;
    if meta.len() != despues.len() || meta.modified().ok() != despues.modified().ok() {
        return Err(Error::Validacion(
            "El archivo cambió mientras se comprobaba. Inténtalo de nuevo.".into(),
        ));
    }
    Ok((
        format!("{}:{}:{:?}", hash.finish(), meta.len(), meta.modified()),
        false,
    ))
}

struct WorkspaceReal<'a> {
    estado: &'a AppState,
    raiz: &'a Path,
    ruta: Option<&'a str>,
}

fn ruta_cli(ruta: &Path) -> String {
    let normal = ruta.to_string_lossy().replace('\\', "/");
    if let Some(unc) = normal.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        normal.strip_prefix("//?/").unwrap_or(&normal).to_string()
    }
}
impl WorkspacePendientes for WorkspaceReal<'_> {
    fn observar(&self) -> Resultado<Observacion> {
        let antes = crate::cm::lectura::rama_actual_workspace(self.estado, self.raiz)?;
        let mut archivos = Vec::new();
        for archivo in crate::ramas::cambios_pendientes_detallados(self.estado, self.raiz)? {
            if self.ruta.is_some_and(|r| r != archivo.ruta) {
                archivos.push(ArchivoObservado {
                    archivo,
                    huella: "no seleccionado".into(),
                    directorio: false,
                });
                continue;
            }
            let local = ruta_local(self.raiz, &archivo.ruta)?;
            if let Some(anterior) = &archivo.ruta_anterior {
                let vieja = ruta_local(self.raiz, anterior)?;
                if vieja.exists()
                    && std::fs::canonicalize(&vieja).ok() != std::fs::canonicalize(&local).ok()
                {
                    return Err(Error::Validacion("La ubicación anterior de un archivo movido está ocupada. Revisa el movimiento antes de descartar.".into()));
                }
            }
            let (huella, directorio) = huella(&local)?;
            archivos.push(ArchivoObservado {
                archivo,
                huella,
                directorio,
            });
        }
        archivos.sort_by(|a, b| a.archivo.ruta.cmp(&b.archivo.ruta));
        let despues = crate::cm::lectura::rama_actual_workspace(self.estado, self.raiz)?;
        if antes.rama != despues.rama || antes.changeset != despues.changeset {
            return Err(Error::Validacion(
                "La rama cambió durante la comprobación".into(),
            ));
        }
        Ok(Observacion {
            rama: antes.rama,
            changeset: antes.changeset,
            archivos,
        })
    }
    fn descartar(&self, archivos: &[ArchivoPendiente]) -> Resultado<()> {
        if archivos.is_empty() {
            return Err(Error::Validacion("La selección está vacía".into()));
        }
        let rutas = archivos
            .iter()
            .map(|a| ruta_local(self.raiz, &a.ruta))
            .collect::<Resultado<Vec<_>>>()?;
        if rutas.iter().map(|r| r.as_os_str().len() + 3).sum::<usize>() > 24000 {
            return Err(Error::Validacion("La selección es demasiado grande para una sola operación de Unity. Descarta archivos por separado.".into()));
        }
        crate::cm::Comando::cm()
            .args(["undo", "--symlink"])
            .args(rutas.iter().map(|r| ruta_cli(r)))
            .en(self.raiz)
            .exigir_exito(self.estado)?;
        Ok(())
    }
}

fn repo_actual(estado: &AppState) -> Resultado<String> {
    let repo = estado.repo_abierto()?;
    Ok(format!("{}@{}", repo.repo, repo.org))
}

pub fn preparar_en(
    estado: &AppState,
    tarea_id: &str,
    ruta: Option<&str>,
) -> Resultado<PlanDescarte> {
    let yo = estado.exigir_permiso("preparar_descartar_pendientes")?;
    let ruta = ruta
        .map(crate::actividad_pendiente::normalizar_ruta)
        .transpose()?;
    let workspace = std::fs::canonicalize(estado.workspace_abierto()?)
        .map_err(|e| Error::Validacion(e.to_string()))?;
    let repo = repo_actual(estado)?;
    let (carpeta, rama) = estado.con_db(|db| {
        Ok((
            db.carpeta().map(Path::to_path_buf),
            autorizar(db.conexion(), &yo.email, yo.rol, tarea_id)?,
        ))
    })?;
    let observacion = WorkspaceReal {
        estado,
        raiz: &workspace,
        ruta: ruta.as_deref(),
    }
    .observar()?;
    let archivos = seleccionar(&observacion, &rama, ruta.as_deref())?;
    let id = (0..16)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect::<String>();
    let plan = PlanDescarte {
        id: id.clone(),
        tarea_id: tarea_id.into(),
        rama,
        todos: ruta.is_none(),
        archivos,
    };
    let guardado = PlanGuardado {
        plan: plan.clone(),
        usuario: yo.email,
        carpeta,
        workspace,
        repo,
        observacion,
        creado: Instant::now(),
    };
    comprobar_contexto(estado, &guardado)?;
    let mut planes = estado
        .planes_descarte
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    planes.retain(|_, p| p.creado.elapsed() < Duration::from_secs(120));
    if planes.len() >= 32 {
        planes.clear();
    }
    planes.insert(id, guardado);
    Ok(plan)
}

fn comprobar_contexto(estado: &AppState, guardado: &PlanGuardado) -> Resultado<()> {
    if estado.usuario_actual().as_deref() != Some(&guardado.usuario)
        || std::fs::canonicalize(estado.workspace_abierto()?)
            .ok()
            .as_ref()
            != Some(&guardado.workspace)
        || repo_actual(estado)? != guardado.repo
    {
        return Err(Error::Validacion(
            "La cuenta, el proyecto o el workspace cambió. Vuelve a comprobar la selección.".into(),
        ));
    }
    let rama = crate::cm::lectura::rama_actual_workspace(estado, &guardado.workspace)?;
    if !rama.rama.eq_ignore_ascii_case(&guardado.plan.rama)
        || rama.changeset != guardado.observacion.changeset
    {
        return Err(Error::Validacion(
            "La rama o el changeset del workspace cambió. Vuelve a comprobar la selección.".into(),
        ));
    }
    estado.con_db(|db| {
        if db.carpeta() != guardado.carpeta.as_deref() {
            return Err(Error::Validacion("El proyecto cambió".into()));
        }
        let yo = crate::identidad::permisos::usuario_actual(db.conexion(), &guardado.usuario)?;
        if autorizar(db.conexion(), &yo.email, yo.rol, &guardado.plan.tarea_id)?
            != guardado.plan.rama
        {
            return Err(Error::Validacion("La rama de la tarea cambió".into()));
        }
        Ok(())
    })
}

pub fn descartar_en(
    estado: &AppState,
    plan_id: &str,
    confirmacion: &str,
) -> Resultado<ResultadoDescarte> {
    estado.exigir_permiso("descartar_pendientes")?;
    let _mutacion = estado
        .iniciar_cambio_workspace()
        .ok_or_else(|| Error::Validacion("Ya hay una operación de cambios en curso".into()))?;
    if confirmacion.trim().to_lowercase() != "descartar" {
        return Err(Error::Validacion("Escribe descartar para confirmar".into()));
    }
    // Si la revisión de Unity VC está corriendo, se espera a que termine (#298).
    let _polling = estado
        .esperar_polling(crate::estado::ESPERA_MAXIMA_REVISION)
        .ok_or_else(|| {
            Error::Validacion(
                "La revisión de Unity VC sigue en curso. Vuelve a intentarlo en unos segundos."
                    .into(),
            )
        })?;
    let _operacion = estado.iniciar_operacion();
    let guardado = estado
        .planes_descarte
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(plan_id)
        .ok_or_else(|| {
            Error::Validacion(
                "La confirmación caducó o ya se usó. Vuelve a comprobar los archivos.".into(),
            )
        })?;
    if guardado.creado.elapsed() > Duration::from_secs(120) {
        return Err(Error::Validacion(
            "La confirmación caducó. Vuelve a comprobar los archivos.".into(),
        ));
    }
    comprobar_contexto(estado, &guardado)?;
    let real = WorkspaceReal {
        estado,
        raiz: &guardado.workspace,
        ruta: if guardado.plan.todos {
            None
        } else {
            guardado.plan.archivos.first().map(|a| a.ruta.as_str())
        },
    };
    // Revisa toda la selección y el contenido antes de ejecutar el único comando de escritura.
    let error = ejecutar_confirmado(
        &real,
        &guardado.observacion,
        &guardado.plan.archivos,
        guardado.plan.todos,
        || comprobar_contexto(estado, &guardado),
    )
    .err()
    .map(|e| e.to_string());
    comprobar_contexto(estado, &guardado)?;
    let pendientes =
        crate::comandos::tareas::cambios_pendientes_en(estado, Some(&guardado.plan.rama))?;
    let error = error.or_else(|| {
        pendientes
            .archivos_detallados
            .iter()
            .any(|a| guardado.plan.archivos.iter().any(|s| s.ruta == a.ruta))
            .then(|| {
                "Unity todavía informa cambios en la selección. Revisa la lista actualizada.".into()
            })
    });
    Ok(ResultadoDescarte { pendientes, error })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use std::cell::RefCell;
    const RAMA: &str = "/main/dev/T-1";
    const AUTOR: &str = "dev@example.test";
    struct Simulado {
        actual: RefCell<Observacion>,
        operaciones: RefCell<Vec<Vec<String>>>,
        fallo_parcial: bool,
    }
    impl WorkspacePendientes for Simulado {
        fn observar(&self) -> Resultado<Observacion> {
            Ok(self.actual.borrow().clone())
        }
        fn descartar(&self, archivos: &[ArchivoPendiente]) -> Resultado<()> {
            self.operaciones
                .borrow_mut()
                .push(archivos.iter().map(|a| a.ruta.clone()).collect());
            if self.fallo_parcial {
                self.actual
                    .borrow_mut()
                    .archivos
                    .retain(|a| a.archivo.ruta != archivos[0].ruta);
                return Err(Error::Cm("Archivo bloqueado".into()));
            }
            self.actual
                .borrow_mut()
                .archivos
                .retain(|a| !archivos.contains(&a.archivo));
            Ok(())
        }
    }
    fn archivo(ruta: &str) -> ArchivoObservado {
        ArchivoObservado {
            archivo: ArchivoPendiente {
                ruta: ruta.into(),
                estado: "CH".into(),
                ruta_anterior: None,
            },
            huella: "contenido-original".into(),
            directorio: false,
        }
    }
    fn escenario() -> Simulado {
        Simulado {
            actual: RefCell::new(Observacion {
                rama: RAMA.into(),
                changeset: Some(129),
                archivos: vec![archivo("Assets/A.cs"), archivo("Assets/B.cs")],
            }),
            operaciones: RefCell::new(vec![]),
            fallo_parcial: false,
        }
    }
    #[test]
    fn descarta_uno_y_todos_solo_sobre_seleccion_confirmada() {
        let ws = escenario();
        let antes = ws.observar().unwrap();
        let uno = seleccionar(&antes, RAMA, Some("Assets/A.cs")).unwrap();
        ejecutar_confirmado(&ws, &antes, &uno, false, || Ok(())).unwrap();
        assert_eq!(
            ws.observar().unwrap().archivos[0].archivo.ruta,
            "Assets/B.cs"
        );
        assert_eq!(ws.operaciones.borrow()[0], vec!["Assets/A.cs"]);
        let antes = ws.observar().unwrap();
        let todos = seleccionar(&antes, RAMA, None).unwrap();
        ejecutar_confirmado(&ws, &antes, &todos, true, || Ok(())).unwrap();
        assert!(ws.observar().unwrap().archivos.is_empty());
        assert!(seleccionar(&ws.observar().unwrap(), RAMA, None).is_err());
    }
    #[test]
    fn no_descarta_contenido_nuevo_ni_cambio_de_rama_o_cabeza() {
        for tipo in ["contenido", "rama", "changeset", "nuevo", "estado"] {
            let ws = escenario();
            let antes = ws.observar().unwrap();
            let todos = seleccionar(&antes, RAMA, None).unwrap();
            {
                let mut a = ws.actual.borrow_mut();
                match tipo {
                    "contenido" => a.archivos[0].huella = "otro-contenido-mismo-nombre".into(),
                    "rama" => a.rama = "/main/dev/otra".into(),
                    "changeset" => a.changeset = Some(130),
                    "nuevo" => a.archivos.push(archivo("Assets/Nuevo.cs")),
                    _ => a.archivos[0].archivo.estado = "AD".into(),
                }
            }
            assert!(
                ejecutar_confirmado(&ws, &antes, &todos, true, || Ok(())).is_err(),
                "{tipo}"
            );
            assert!(ws.operaciones.borrow().is_empty());
        }
        let ws = escenario();
        let antes = ws.observar().unwrap();
        let uno = seleccionar(&antes, RAMA, Some("Assets/A.cs")).unwrap();
        ws.actual.borrow_mut().archivos[1].huella = "cambio-ajeno-a-la-seleccion".into();
        ejecutar_confirmado(&ws, &antes, &uno, false, || Ok(())).unwrap();
        assert_eq!(ws.observar().unwrap().archivos.len(), 1);
    }
    #[test]
    fn rutas_y_carpetas_no_amplian_el_descarte_individual() {
        let ws = escenario();
        let mut antes = ws.observar().unwrap();
        for ruta in [
            "../secreto",
            "C:/secreto",
            "/absoluto",
            "Assets/../B.cs",
            "--all",
        ] {
            assert!(seleccionar(&antes, RAMA, Some(ruta)).is_err());
        }
        assert!(seleccionar(&antes, "/main/dev/otra", None).is_err());
        let mut carpeta = archivo("Assets");
        carpeta.directorio = true;
        antes.archivos.push(carpeta);
        assert!(seleccionar(&antes, RAMA, Some("Assets")).is_err());
        assert!(seleccionar(&antes, RAMA, None).is_ok());
        antes.archivos.push(archivo("../escape"));
        assert!(seleccionar(&antes, RAMA, None).is_err());
    }
    #[test]
    fn permiso_solo_responsable_o_gestor_incluye_en_espera() {
        let db = Db::en_memoria().unwrap();
        let c = db.conexion();
        let mut t = Tarea::nueva(
            "T-1",
            "Prueba",
            TipoTarea::Scripting,
            "creador@example.test",
            "2026-12-08",
        );
        t.rama_asociada = Some(RAMA.into());
        t.asignado_a = Some(AUTOR.into());
        db::tareas::insertar(c, &t).unwrap();
        for rol in Rol::TODOS {
            assert!(autorizar(c, AUTOR, *rol, "T-1").is_ok());
            assert_eq!(
                autorizar(c, "otro@example.test", *rol, "T-1").is_ok(),
                rol.es_lider_o_admin()
            );
        }
        let mut espera = Tarea::nueva(
            "T-1-1",
            "En espera",
            TipoTarea::SinDefinir,
            AUTOR,
            "2026-12-08",
        );
        espera.tarea_padre_id = Some("T-1".into());
        db::tareas::insertar(c, &espera).unwrap();
        assert_eq!(
            autorizar(c, AUTOR, Rol::Desarrollador, "T-1-1").unwrap(),
            RAMA
        );
        t.eliminada = true;
        db::tareas::actualizar(c, &t).unwrap();
        assert!(autorizar(c, AUTOR, Rol::Administrador, "T-1").is_err());
    }
    #[test]
    fn revocacion_final_y_fallo_parcial_no_se_presentan_como_exito() {
        let mut ws = escenario();
        let antes = ws.observar().unwrap();
        let seleccion = seleccionar(&antes, RAMA, None).unwrap();
        assert!(
            ejecutar_confirmado(&ws, &antes, &seleccion, true, || Err(Error::SinPermiso)).is_err()
        );
        assert!(ws.operaciones.borrow().is_empty());
        ws.fallo_parcial = true;
        assert!(ejecutar_confirmado(&ws, &antes, &seleccion, true, || Ok(())).is_err());
        assert_eq!(
            ws.observar().unwrap().archivos.len(),
            1,
            "la consulta posterior refleja lo que realmente queda"
        );
    }
    #[test]
    fn rutas_absolutas_para_cli_conservan_espacios_y_unc() {
        assert_eq!(
            ruta_cli(Path::new(r"\\?\D:\Unity\Mi proyecto\Assets\A.cs")),
            "D:/Unity/Mi proyecto/Assets/A.cs"
        );
        assert_eq!(
            ruta_cli(Path::new(r"\\?\UNC\equipo\proyecto\Assets\A.cs")),
            "//equipo/proyecto/Assets/A.cs"
        );
        assert_eq!(
            ruta_cli(Path::new("/proyectos/Unity/Assets/-r.cs")),
            "/proyectos/Unity/Assets/-r.cs"
        );
    }

    #[test]
    fn confirmacion_caduca_y_no_se_puede_reutilizar() {
        let estado = AppState::default();
        let db = Db::en_memoria().unwrap();
        db::usuarios::insertar(
            db.conexion(),
            &db::usuarios::Usuario {
                email: AUTOR.into(),
                nombre: "Prueba".into(),
                apellido: String::new(),
                rol: Rol::Desarrollador,
                fecha_alta: "2026-12-08".into(),
            },
        )
        .unwrap();
        estado.abrir_proyecto(db);
        estado.fijar_usuario(Some(AUTOR));
        let observado = escenario().observar().unwrap();
        let plan = PlanGuardado {
            plan: PlanDescarte {
                id: "caducado".into(),
                tarea_id: "T-1".into(),
                rama: RAMA.into(),
                todos: true,
                archivos: observado
                    .archivos
                    .iter()
                    .map(|a| a.archivo.clone())
                    .collect(),
            },
            usuario: AUTOR.into(),
            carpeta: None,
            workspace: PathBuf::from("no-se-utiliza"),
            repo: "no-se-utiliza".into(),
            observacion: observado,
            creado: Instant::now() - Duration::from_secs(121),
        };
        estado
            .planes_descarte
            .lock()
            .unwrap()
            .insert("caducado".into(), plan);
        assert!(descartar_en(&estado, "caducado", "")
            .unwrap_err()
            .to_string()
            .contains("Escribe descartar"));
        assert!(estado
            .planes_descarte
            .lock()
            .unwrap()
            .contains_key("caducado"));
        assert!(descartar_en(&estado, "caducado", "descartar")
            .unwrap_err()
            .to_string()
            .contains("caducó"));
        assert!(!estado
            .planes_descarte
            .lock()
            .unwrap()
            .contains_key("caducado"));
        assert!(descartar_en(&estado, "caducado", "descartar").is_err());
        assert!(
            estado.iniciar_polling().is_some(),
            "las guardas se liberan también si la confirmación falla"
        );
    }

    #[test]
    fn espera_a_que_termine_la_revision_en_curso() {
        // #298: con una revisión de Unity VC corriendo, descartar espera a que termine
        // en vez de fallar con "actualización en curso".
        let estado = AppState::default();
        let db = Db::en_memoria().unwrap();
        db::usuarios::insertar(
            db.conexion(),
            &db::usuarios::Usuario {
                email: AUTOR.into(),
                nombre: "Prueba".into(),
                apellido: String::new(),
                rol: Rol::Desarrollador,
                fecha_alta: "2026-12-08".into(),
            },
        )
        .unwrap();
        estado.abrir_proyecto(db);
        estado.fijar_usuario(Some(AUTOR));
        let revision = estado.iniciar_polling().unwrap();
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(revision);
            });
            let inicio = Instant::now();
            let error = descartar_en(&estado, "sin-plan", "descartar")
                .unwrap_err()
                .to_string();
            assert!(inicio.elapsed() >= Duration::from_millis(250), "esperó");
            assert!(
                error.contains("caducó o ya se usó"),
                "pasó la espera y siguió con el plan: {error}"
            );
        });
        assert!(estado.iniciar_polling().is_some(), "la guarda se suelta");
    }

    #[test]
    fn lease_de_mutacion_es_exclusivo_y_se_libera() {
        let estado = AppState::default();
        let guarda = estado.iniciar_cambio_workspace().unwrap();
        assert!(estado.iniciar_cambio_workspace().is_none());
        drop(guarda);
        assert!(estado.iniciar_cambio_workspace().is_some());
    }
}
