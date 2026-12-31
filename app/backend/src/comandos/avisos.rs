//! Comandos y ciclo de vida de los avisos de Windows (#334): revisar lo nuevo, el ícono junto al reloj y
//! seguir con la ventana cerrada. Son de la app, no de un proyecto.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

use crate::avisos::{self, windows, Aviso, Categoria, Preferencias};
use crate::error::{Error, Resultado};
use crate::estado::AppState;

/// La interfaz pide el destino con `tomar_destino_aviso` al recibirlo.
pub const EVENTO_ABRIR: &str = "abrir-aviso";
const VENTANA: &str = "main";
const ICONO: &str = "avisos";
/// El equipo y las solicitudes se piden al servidor: menos seguido que los eventos.
const CADA_EQUIPO: Duration = Duration::from_secs(60);
const CADA_VERSION: Duration = Duration::from_secs(6 * 60 * 60);
/// Al arrancar con Windows, cuánto se espera a que la interfaz abra el último proyecto.
const ESPERA_ARRANQUE: Duration = Duration::from_secs(120);

#[derive(Default)]
pub struct Avisos {
    destino: Mutex<Option<String>>,
    ultima_red: Mutex<Option<Instant>>,
    ultima_version: Mutex<Option<Instant>>,
    revisando: AtomicBool,
    abriendo: AtomicBool,
}

#[derive(Debug, Serialize)]
pub struct EstadoAvisos {
    pub preferencias: Preferencias,
    pub categorias: Vec<Categoria>,
}

fn carpeta(app: &AppHandle) -> Resultado<PathBuf> {
    app.path()
        .app_config_dir()
        .map_err(|e| Error::Interno(format!("no se encontró la carpeta de ajustes: {e}")))
}

fn preferencias(app: &AppHandle) -> Preferencias {
    carpeta(app).map(|c| avisos::leer(&c)).unwrap_or_default()
}

/// ¿Sigue viva al cerrar la ventana?
pub fn en_segundo_plano(app: &AppHandle) -> bool {
    let p = preferencias(app);
    p.activos && p.segundo_plano
}

/// Lo que se puede encender según el rol en el proyecto abierto.
#[tauri::command(async)]
pub fn estado_avisos(app: AppHandle, estado: State<'_, AppState>) -> Resultado<EstadoAvisos> {
    Ok(EstadoAvisos {
        preferencias: preferencias(&app),
        categorias: estado
            .exigir_permiso("obtener_notificaciones")
            .map(|yo| avisos::categorias(yo.rol))
            .unwrap_or_default(),
    })
}

#[tauri::command(async)]
pub fn guardar_avisos(
    app: AppHandle,
    estado: State<'_, AppState>,
    preferencias: Preferencias,
) -> Resultado<EstadoAvisos> {
    let p = preferencias.validar()?;
    let ajustes = carpeta(&app)?;
    aplicar_en_windows(&app, &p)?;
    avisos::escribir(&ajustes, &p)?;
    estado_avisos(app, estado)
}

/// Deja Windows de acuerdo con las preferencias.
fn aplicar_en_windows(app: &AppHandle, p: &Preferencias) -> Resultado<()> {
    if p.activos {
        windows::registrar(&carpeta(app)?)?;
    } else {
        windows::quitar_registro();
    }
    windows::arrancar_con_windows(p.abrir_con_windows)?;
    mostrar_icono(app, p.activos && p.segundo_plano)
}

#[tauri::command(async)]
pub fn probar_aviso() -> Resultado<()> {
    windows::mostrar(&Aviso {
        categoria: "prueba",
        titulo: "Los avisos funcionan".into(),
        cuerpo: "Haz clic para volver a Ajustes.".into(),
        destino: "ajustes".into(),
    })
}

/// A dónde llevar tras el clic en un aviso; se entrega una sola vez.
#[tauri::command]
pub fn tomar_destino_aviso(avisos: State<'_, Avisos>) -> Resultado<Option<String>> {
    Ok(avisos
        .destino
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take())
}

/// Abre la ventana (o la trae al frente) y, si viene de un aviso, la lleva a su destino.
/// Fuera del hilo principal: crear la ventana ahí se bloquea en Windows.
pub fn abrir(app: &AppHandle, destino: Option<String>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let avisos = app.state::<Avisos>();
        if destino.is_some() {
            *avisos.destino.lock().unwrap_or_else(|e| e.into_inner()) = destino;
        }
        if avisos.abriendo.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(v) = app.get_webview_window(VENTANA) {
            if v.is_visible().unwrap_or(true) {
                let _ = v.unminimize();
                let _ = v.show();
                let _ = v.set_focus();
            } else {
                crate::ventana::mostrar(&v, carpeta(&app).ok().as_deref());
            }
            let _ = app.emit(EVENTO_ABRIR, ());
        } else if let Some(config) = app.config().app.windows.first() {
            if let Ok(v) = WebviewWindowBuilder::from_config(&app, config).and_then(|b| b.build()) {
                crate::ventana::mostrar(&v, carpeta(&app).ok().as_deref());
            }
        }
        avisos.abriendo.store(false, Ordering::SeqCst);
    });
}

fn salir(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if app.state::<AppState>().hay_operacion_en_curso() {
            app.dialog()
                .message("Hay una operación en curso. Espera a que termine para salir.")
                .title("BranchBoard")
                .blocking_show();
            return;
        }
        let sale = app
            .dialog()
            .message("No recibirás avisos hasta que vuelvas a abrir BranchBoard.")
            .title("Salir de BranchBoard")
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Salir".into(),
                "Cancelar".into(),
            ))
            .blocking_show();
        if sale {
            if let Some(v) = app.get_webview_window(VENTANA) {
                crate::ventana::recordar(&v);
            }
            app.exit(0);
        }
    });
}

fn mostrar_icono(app: &AppHandle, mostrar: bool) -> Resultado<()> {
    if !mostrar {
        app.remove_tray_by_id(ICONO);
        return Ok(());
    }
    if app.tray_by_id(ICONO).is_some() {
        return Ok(());
    }
    let crear = || -> tauri::Result<()> {
        let menu = Menu::with_items(
            app,
            &[
                &MenuItem::with_id(app, "abrir", "Abrir", true, None::<&str>)?,
                &MenuItem::with_id(app, "salir", "Salir", true, None::<&str>)?,
            ],
        )?;
        let mut icono = TrayIconBuilder::with_id(ICONO)
            .tooltip("BranchBoard")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, e| match e.id().as_ref() {
                "abrir" => abrir(app, None),
                "salir" => salir(app),
                _ => {}
            })
            .on_tray_icon_event(|icono, e| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = e
                {
                    abrir(icono.app_handle(), None);
                }
            });
        if let Some(imagen) = app.default_window_icon() {
            icono = icono.icon(imagen.clone());
        }
        icono.build(app).map(|_| ())
    };
    crear().map_err(|e| Error::Interno(format!("no se pudo poner el ícono junto al reloj: {e}")))
}

/// Al abrir la app. `true`: arrancó con Windows y se queda sin ventana.
pub fn iniciar(app: &AppHandle) -> bool {
    let argumentos: Vec<String> = std::env::args().collect();
    let p = preferencias(app);
    if p.activos {
        // Un fallo aquí no impide abrir la app.
        let _ = aplicar_en_windows(app, &p);
    }
    *app.state::<Avisos>()
        .destino
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = windows::destino_de_argumentos(&argumentos);
    let escondida = p.segundo_plano && argumentos.iter().any(|a| a == windows::ARG_SEGUNDO_PLANO);
    if escondida {
        soltar_ventana_escondida(app.clone());
    }
    escondida
}

/// Al arrancar con Windows, la interfaz (oculta) entra al último proyecto como siempre; después sobra.
fn soltar_ventana_escondida(app: AppHandle) {
    std::thread::spawn(move || {
        let inicio = Instant::now();
        while inicio.elapsed() < ESPERA_ARRANQUE
            && app.state::<AppState>().con_db(|_| Ok(())).is_err()
        {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::thread::sleep(Duration::from_secs(10));
        if let Some(v) = app.get_webview_window(VENTANA) {
            if !v.is_visible().unwrap_or(true) {
                let _ = v.destroy();
            }
        }
    });
}

fn toca(marca: &Mutex<Option<Instant>>, cada: Duration) -> bool {
    let mut marca = marca.lock().unwrap_or_else(|e| e.into_inner());
    if marca.is_some_and(|m| m.elapsed() < cada) {
        return false;
    }
    *marca = Some(Instant::now());
    true
}

/// Muestra lo nuevo desde la última revisión. La llama el temporizador del servidor.
/// Olvida hasta dónde se avisó en el proyecto abierto: la próxima revisión solo marca el punto de partida.
pub fn olvidar_vistos(app: &AppHandle) -> Resultado<()> {
    let estado = app.state::<AppState>();
    let yo = estado.exigir_permiso("obtener_notificaciones")?;
    let clave = estado.con_db(|db| avisos::clave(db.conexion(), &yo.email))?;
    let ajustes = carpeta(app)?;
    let mut vistos = avisos::leer_vistos(&ajustes);
    vistos.proyectos.remove(&clave);
    avisos::escribir_vistos(&ajustes, &vistos)
}

pub fn revisar(app: &AppHandle) {
    let avisos = app.state::<Avisos>();
    if avisos.revisando.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = revisar_en(app, &avisos);
    avisos.revisando.store(false, Ordering::SeqCst);
}

fn revisar_en(app: &AppHandle, memoria: &Avisos) -> Resultado<()> {
    let ajustes = carpeta(app)?;
    let p = avisos::leer(&ajustes);
    let ahora = chrono::Local::now();
    // En el descanso no se mueve nada: al terminar sale lo acumulado, junto.
    if !p.activos || p.descansando(ahora.time()) {
        return Ok(());
    }
    let mut vistos = avisos::leer_vistos(&ajustes);
    let mut nuevos = Vec::new();
    if let Ok(yo) = app
        .state::<AppState>()
        .exigir_permiso("obtener_notificaciones")
    {
        let estado = app.state::<AppState>();
        let clave = estado.con_db(|db| avisos::clave(db.conexion(), &yo.email))?;
        let marcas = vistos.proyectos.entry(clave).or_default();
        nuevos = estado
            .con_db(|db| avisos::recolectar(db.conexion(), &yo.email, yo.rol, &p, marcas, ahora))?;
        if toca(&memoria.ultima_red, CADA_EQUIPO) {
            let mut red = Vec::new();
            if let Ok(equipo) = crate::comandos::usuarios::listar_usuarios(app.state()) {
                let equipo: Vec<_> = equipo
                    .into_iter()
                    .filter(|u| !u.propio && !u.invitado)
                    .map(|u| {
                        let nombre = format!("{} {}", u.nombre, u.apellido).trim().to_string();
                        (format!("{nombre}|{}", u.fecha_alta), nombre)
                    })
                    .collect();
                red.extend(avisos::de_equipo(&equipo, marcas));
            }
            if yo.rol.es_lider_o_admin() {
                if let Ok(lista) = crate::comandos::usuarios::listar_solicitudes_acceso(app.state())
                {
                    let lista: Vec<_> = lista
                        .into_iter()
                        .map(|s| {
                            let nombre = format!("{} {}", s.nombre, s.apellido).trim().to_string();
                            let quien = if nombre.is_empty() { s.correo } else { nombre };
                            (format!("{}|{}", s.usuario_id, s.solicitado_en), quien)
                        })
                        .collect();
                    red.extend(avisos::de_solicitudes(&lista, marcas));
                }
            }
            nuevos.extend(avisos::filtrar(red, yo.rol, &p));
        }
    }
    if !p.apagadas.contains("version") && toca(&memoria.ultima_version, CADA_VERSION) {
        let info = tauri::async_runtime::block_on(
            crate::comandos::actualizaciones::buscar_actualizacion(app.clone()),
        );
        if let Some(version) = info.ok().and_then(|i| i.version_nueva) {
            if vistos.version.as_ref() != Some(&version) {
                nuevos.push(Aviso {
                    categoria: "version",
                    titulo: format!("BranchBoard {version} ya está disponible"),
                    cuerpo: "Instálala desde Ajustes.".into(),
                    destino: "ajustes".into(),
                });
                vistos.version = Some(version);
            }
        }
    }
    // Primero se guarda hasta dónde se llegó: si no se puede, es mejor callar que repetir cada vez.
    avisos::escribir_vistos(&ajustes, &vistos)?;
    let mirando = app
        .get_webview_window(VENTANA)
        .is_some_and(|v| v.is_focused().unwrap_or(false));
    if !mirando {
        for a in avisos::agrupar(nuevos) {
            windows::mostrar(&a)?;
        }
    }
    Ok(())
}
