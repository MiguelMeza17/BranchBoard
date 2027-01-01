//! Backend de BranchBoard (Tauri). Diseño completo en `documentacion/BACKEND.md`.
//!
//! Organización:
//! - `comandos/` — lo que el frontend llama con `invoke`, por área.
//! - `db` — SQLite local.
//! - `checkins` — check-ins de la rama de una tarea, copiados a `commits`.
//! - `cm` — Unity Version Control (subproceso `cm`).
//! - `ramas` — ramas de tareas y sus protecciones.
//! - `servidor` — API REST del servidor de Unity VC (con PAT).
//! - `eventos` — bandeja de salida y recepción del servidor.
//! - `identidad` — quién es el usuario, equipo y permisos.
//! - `proyecto` — ajustes del proyecto entero: nombre, configuración e imagen.
//! - `mcp` — servidor local para que una IA lea el proyecto y cree tareas (#315).
//! - `modelo` — tipos del dominio (roles, estados…), iguales a los del frontend.
//! - `error` — error común `{ codigo, mensaje }`.
//! - `estado` — estado compartido de la app.

pub mod actividad_pendiente;
pub mod avance;
pub mod avisos;
pub mod cambios_directos;
pub mod chat;
pub mod checkins;
pub mod cm;
pub mod comandos;
pub mod comentarios;
pub mod db;
pub mod descarte_pendientes;
pub mod diff;
pub mod documentos;
pub mod eliminacion_checkins;
pub mod entrantes;
pub mod error;
pub mod escena_unity;
pub mod estado;
pub mod eventos;
pub mod exportacion;
pub mod guardados;
pub mod identidad;
pub mod instalacion;
pub mod mcp;
pub mod modelo;
pub mod notificaciones;
pub mod proyecto;
pub mod proyecto_local;
pub mod proyecto_servidor;
pub mod ramas;
pub mod ramas_existentes;
pub mod recorte;
pub mod recursos;
pub mod revision;
pub mod servidor;
pub mod sprints;
pub mod supabase;
pub mod tareas;
pub mod unity;
pub mod ventana;
pub mod warp;

use tauri::{Emitter, Manager, WindowEvent};

use comandos::{
    acceso, actualizaciones, chat as comandos_chat, cm as comandos_cm, cuenta, datos,
    documentos as comandos_documentos, eventos as comandos_eventos,
    notificaciones as comandos_notificaciones, proyecto as comandos_proyecto,
    proyecto_local as comandos_proyecto_local, proyecto_servidor as comandos_proyecto_servidor,
    sistema, sprints as comandos_sprints, tareas as comandos_tareas, usuarios,
    vistos as comandos_vistos, warp as comandos_warp,
};

/// Cadencia del temporizador en segundo plano mientras la app está abierta (#104, #117).
const INTERVALO_POLLING_SEGUNDOS: u64 = 15;
/// Cadencia con la ventana cerrada, cuando solo se escucha para avisar (#334).
const INTERVALO_SEGUNDO_PLANO_SEGUNDOS: u64 = 30;

fn disparar_polling(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let estado = app.state::<estado::AppState>();
        match comandos_eventos::revisar_todo_en(&estado) {
            Ok(resumen) => {
                if resumen.hubo_cambios() {
                    let _ = app.emit(comandos_eventos::EVENTO_UNITY_ACTUALIZADO, &resumen);
                }
                if let Some(ref alerta) = resumen.alerta_rama_ajena {
                    let _ = app.emit(comandos_eventos::EVENTO_RAMA_AJENA, alerta);
                }
            }
            Err(error::Error::SesionUnityVcCaducada) => {
                let _ = app.emit(cm::sesion::EVENTO_SESION_CADUCADA, ());
            }
            Err(_) => {}
        }
        sincronizar_servidor(&app);
    });
}

/// Una vuelta con el servidor de Supabase: sube la bandeja de salida (#238) y baja y aplica lo nuevo
/// (#239). Sin proyecto abierto, o con otra sincronización en curso, no hace nada.
fn sincronizar_servidor(app: &tauri::AppHandle) {
    let estado = app.state::<estado::AppState>();
    if let Ok(Some(resumen)) = comandos_eventos::sincronizar_con_servidor_en(&estado) {
        let _ = app.emit(comandos_eventos::EVENTO_BANDEJA_SALIDA, &resumen.bandeja);
        if resumen.recibidos.hubo_cambios() {
            let _ = app.emit(
                comandos_eventos::EVENTO_EVENTOS_RECIBIDOS,
                &resumen.recibidos,
            );
        }
    }
}

/// Las operaciones que modifican datos protegen el cierre. Las consultas de
/// arranque y refresco no lo bloquean (ver "Bloquear el cierre" en BACKEND.md).
fn manejar_evento_ventana(ventana: &tauri::Window, evento: &WindowEvent) {
    match evento {
        WindowEvent::CloseRequested { api, .. } => {
            let estado = ventana.state::<estado::AppState>();
            if estado.hay_operacion_en_curso() {
                api.prevent_close();
                let _ = ventana.emit(sistema::EVENTO_CIERRE_BLOQUEADO, ());
            } else {
                if let Some(v) = ventana.app_handle().get_webview_window(ventana.label()) {
                    crate::ventana::recordar(&v);
                }
            }
        }
        WindowEvent::Focused(true) => {
            disparar_polling(ventana.app_handle().clone());
        }
        _ => {}
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut app = tauri::Builder::default();
    // Tiene que ser el primer plugin. El clic en un aviso abre la app otra vez: se lo pasa a la que ya
    // corre. En desarrollo no, para poder tener abierta también la instalada.
    if !cfg!(debug_assertions) || std::env::var_os("BB_INSTANCIA_UNICA").is_some() {
        app = app.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == avisos::windows::ARG_SEGUNDO_PLANO) {
                comandos::avisos::abrir(app, avisos::windows::destino_de_argumentos(&args));
            }
        }));
    }
    app.plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(estado::AppState::default())
        .manage(mcp::Mcp::default())
        .manage(comandos::avisos::Avisos::default())
        .setup(|app| {
            let escondida = comandos::avisos::iniciar(app.handle());
            if let Some(principal) = app.get_webview_window("main").filter(|_| !escondida) {
                let ajustes = app.path().app_config_dir().ok();
                ventana::mostrar(&principal, ajustes.as_deref());
            }
            comandos::mcp::encender_si_estaba(app.handle());
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(INTERVALO_POLLING_SEGUNDOS));
                // Sin ventana solo se escucha el servidor: Unity VC se revisa al volver a abrirla.
                if handle.get_webview_window("main").is_some() {
                    disparar_polling(handle.clone());
                }
            });
            // El servidor se consulta más seguido que Unity VC (decisión de #239: ~5 s).
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                let con_ventana = handle.get_webview_window("main").is_some();
                std::thread::sleep(std::time::Duration::from_secs(if con_ventana {
                    comandos_eventos::INTERVALO_SERVIDOR_SEGUNDOS
                } else {
                    INTERVALO_SEGUNDO_PLANO_SEGUNDOS
                }));
                sincronizar_servidor(&handle);
                comandos::avisos::revisar(&handle);
            });
            Ok(())
        })
        .on_window_event(manejar_evento_ventana)
        .invoke_handler(tauri::generate_handler![
            sistema::ping,
            comandos::logs_unity::logs_unity_para_terminar,
            comandos::avisos::estado_avisos,
            comandos::avisos::guardar_avisos,
            comandos::avisos::probar_aviso,
            comandos::avisos::tomar_destino_aviso,
            comandos::mcp::estado_mcp,
            comandos::mcp::activar_mcp,
            comandos::mcp::renovar_clave_mcp,
            comandos::mcp::solo_lectura_mcp,
            comandos::diff::diff_rama,
            comandos::diff::diff_changeset,
            comandos::diff::diff_archivo,
            entrantes::cambios_entrantes,
            entrantes::unir_cambios_entrantes,
            sistema::hay_operacion_en_curso,
            sistema::cerrar_proyecto,
            sistema::elegir_carpeta,
            sistema::elegir_archivos,
            sistema::elegir_carpeta_nueva,
            comandos_warp::estado_warp,
            comandos_warp::alternar_warp,
            comandos_warp::instalar_warp,
            cuenta::registrar_cuenta,
            cuenta::iniciar_sesion_branchboard,
            cuenta::sesion_branchboard,
            cuenta::cerrar_sesion_branchboard,
            comandos_cm::estado_cm,
            comandos_cm::instalar_cm,
            comandos_cm::sesion_unity_vc,
            comandos_cm::iniciar_sesion_unity_vc,
            comandos_cm::reconectar_unity_vc,
            comandos_cm::cerrar_sesion_unity_vc,
            comandos_cm::listar_workspaces_locales,
            comandos_cm::listar_tus_proyectos,
            comandos_cm::listar_proyectos_servidor,
            comandos_cm::clonar_proyecto,
            comandos_cm::crear_proyecto,
            comandos_cm::traer_proyecto,
            comandos_cm::abrir_unity_cloud,
            acceso::entrar_a_proyecto,
            acceso::vincular_proyecto_servidor,
            acceso::listar_proyectos_del_servidor,
            actualizaciones::buscar_actualizacion,
            actualizaciones::instalar_actualizacion,
            datos::listar_backups,
            datos::restaurar_backup,
            comandos_eventos::sincronizar_eventos,
            comandos_eventos::revisar_actualizaciones,
            comandos_eventos::eventos_por_subir,
            usuarios::listar_usuarios,
            usuarios::crear_usuario,
            usuarios::solicitar_acceso,
            usuarios::retirar_solicitud_acceso,
            usuarios::listar_solicitudes_acceso,
            usuarios::aprobar_solicitud_acceso,
            usuarios::rechazar_solicitud_acceso,
            usuarios::cambiar_rol,
            usuarios::eliminar_usuario,
            comandos_tareas::listar_tareas,
            comandos_tareas::crear_tarea,
            comandos_tareas::crear_tarea_con_subtareas,
            comandos_tareas::editar_tarea,
            comandos_tareas::mover_tarea,
            comandos_tareas::tomar_tarea,
            comandos_tareas::asignar_tarea,
            comandos_tareas::desasignar_tarea,
            comandos_tareas::quitar_responsable,
            comandos_tareas::cambiar_estado,
            comandos_tareas::borrar_progreso,
            comandos_tareas::reabrir_tarea,
            comandos_tareas::aprobar_tarea,
            comandos_tareas::aprobar_tareas,
            comandos_tareas::editar_y_aprobar_tarea,
            comandos_tareas::advertir_tarea_pendiente,
            comandos_tareas::listar_ediciones_pendientes,
            comandos_tareas::proponer_edicion,
            comandos_tareas::aprobar_modificacion,
            comandos_tareas::aprobar_modificaciones,
            comandos_tareas::rechazar_modificacion,
            comandos_tareas::listar_papelera,
            comandos_tareas::eliminar_tarea,
            comandos_tareas::eliminar_definitivamente,
            comandos_tareas::vaciar_papelera,
            comandos_tareas::restaurar_tarea,
            comandos_tareas::comentar_tarea,
            comandos_tareas::listar_comentarios,
            comandos_tareas::cambios_pendientes,
            comandos_tareas::preparar_descartar_pendientes,
            comandos_tareas::descartar_pendientes,
            comandos_tareas::listar_actividad_pendiente,
            comandos_tareas::cambiar_a_rama_tarea,
            comandos_tareas::llevar_cambios_a_tarea,
            comandos_tareas::cambios_guardados,
            comandos_tareas::guardar_cambios,
            comandos_tareas::recuperar_cambios,
            comandos_tareas::descartar_guardados,
            comandos_tareas::hacer_checkin,
            comandos_tareas::preparar_eliminar_checkin,
            comandos_tareas::eliminar_checkin,
            comandos_tareas::crear_rama_desde_espera,
            comandos_tareas::listar_cambios_prestados,
            comandos_tareas::traer_cambios,
            comandos_tareas::devolver_cambios_prestados,
            comandos_tareas::eliminar_cambios_ajenos,
            cambios_directos::trasladar_cambios_directos,
            comandos_tareas::volver_a_dev,
            comandos_tareas::asignar_revision,
            comandos_tareas::autorizar_merge,
            comandos_tareas::rechazar_revision,
            comandos_tareas::listar_commits,
            comandos_tareas::abrir_en_unity,
            comandos_tareas::abrir_resolucion_conflicto,
            comandos::recursos::revisar_recursos,
            comandos::recursos::listar_assets,
            comandos::recursos::buscar_assets,
            comandos::recursos::miniatura_recurso,
            comandos::recursos::ruta_para_ver,
            comandos::recursos::leer_script,
            comandos::recursos::clases_de_script,
            comandos::recursos::onda_audio,
            comandos::recursos::partes_modelo,
            comandos::recursos::recursos_de_tarea,
            comandos::recursos::asignar_recurso,
            comandos_sprints::listar_sprints,
            comandos_sprints::crear_sprint,
            comandos_sprints::asignar_tarea_a_sprint,
            comandos_sprints::asignar_tarea_a_backlog,
            comandos_sprints::asignar_backlog_a_sprint,
            comandos_sprints::cerrar_sprint,
            comandos_sprints::datos_avance_sprint,
            comandos_sprints::datos_avance_backlog,
            comandos_sprints::datos_avance_general,
            comandos_notificaciones::obtener_notificaciones,
            comandos_notificaciones::marcar_leida,
            comandos_notificaciones::desmarcar_leida,
            comandos_notificaciones::marcar_todas_leidas,
            comandos_notificaciones::eliminar_notificacion,
            comandos_notificaciones::eliminar_notificaciones_leidas,
            comandos_notificaciones::enviar_mensaje,
            comandos_notificaciones::solicitar_accion_bd,
            comandos_chat::obtener_chat,
            comandos_chat::conversaciones_sin_leer,
            comandos_chat::enviar_chat,
            comandos_chat::crear_grupo_chat,
            comandos_chat::marcar_chat_leido,
            comandos_chat::eliminar_chat,
            comandos_chat::silenciar_chat,
            comandos_chat::quitar_silencio_chat,
            comandos_chat::fijar_mensaje_chat,
            comandos_chat::reaccionar_chat,
            comandos_chat::salir_grupo_chat,
            comandos_chat::agregar_a_grupo_chat,
            comandos_documentos::listar_documentos,
            comandos_documentos::subir_documentos,
            comandos_documentos::aprobar_documento,
            comandos_documentos::eliminar_documento,
            comandos_documentos::abrir_documento,
            comandos_proyecto::obtener_configuracion_proyecto,
            comandos_proyecto::renombrar_proyecto,
            comandos_proyecto::eliminar_proyecto,
            comandos_proyecto::actualizar_configuracion_proyecto,
            comandos_proyecto::subir_imagen_proyecto,
            comandos_proyecto_local::crear_proyecto_local,
            comandos_proyecto_servidor::crear_proyecto_servidor,
            comandos_proyecto_servidor::abrir_proyecto_servidor,
            comandos::subir_proyecto::subir_proyecto_al_servidor,
            comandos::subir_proyecto::proyecto_en_el_servidor,
            comandos_proyecto_local::abrir_proyecto_local,
            comandos_proyecto_local::listar_proyectos_locales,
            comandos_proyecto_local::exportar_proyecto_local,
            comandos_proyecto_local::importar_proyecto_local,
            comandos_vistos::marcar_visto,
            comandos_vistos::obtener_vistos,
        ])
        .build(tauri::generate_context!())
        .expect("error al iniciar BranchBoard")
        .run(|app, evento| {
            // Sin código: se cerró la última ventana. "Salir" y actualizar sí traen código.
            if let tauri::RunEvent::ExitRequested {
                api, code: None, ..
            } = evento
            {
                if comandos::avisos::en_segundo_plano(app) {
                    api.prevent_exit();
                }
            }
        });
}
