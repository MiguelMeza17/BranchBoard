//! Comandos Tauri del servidor MCP (#315): son de la app, no de un proyecto. Lo que la IA pide dentro
//! de un proyecto revisa el rol en cada herramienta.

use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::mcp::{self, protocolo, EstadoMcp, Mcp, Responder};
use crate::servidor::pat::LlaveroSistema;

fn carpeta(app: &AppHandle) -> Resultado<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .map_err(|e| Error::Interno(format!("no se encontró la carpeta de ajustes: {e}")))
}

fn encender(app: &AppHandle) -> Resultado<()> {
    let handle = app.clone();
    let responder: Responder = Arc::new(move |mensaje| {
        let r = protocolo::responder_en(
            &handle.state::<AppState>(),
            mensaje,
            handle.state::<Mcp>().solo_lectura(),
        );
        if r.cambio {
            let _ = handle.emit(mcp::EVENTO_CAMBIO, ());
        }
        r.texto
    });
    app.state::<Mcp>()
        .encender(&carpeta(app)?, &LlaveroSistema, responder)
}

/// Al abrir la app: lo enciende si quedó encendido. Un fallo no impide abrirla; Ajustes lo muestra apagado.
pub fn encender_si_estaba(app: &AppHandle) {
    if carpeta(app).is_ok_and(|c| mcp::estaba_activo(&c)) {
        let _ = encender(app);
    }
}

#[tauri::command(async)]
pub fn estado_mcp(mcp: State<'_, Mcp>) -> Resultado<EstadoMcp> {
    mcp.estado(&LlaveroSistema)
}

#[tauri::command(async)]
pub fn activar_mcp(app: AppHandle, mcp: State<'_, Mcp>, activo: bool) -> Resultado<EstadoMcp> {
    if activo {
        encender(&app)?;
    } else {
        mcp.apagar(&carpeta(&app)?)?;
    }
    mcp.estado(&LlaveroSistema)
}

#[tauri::command(async)]
pub fn solo_lectura_mcp(app: AppHandle, mcp: State<'_, Mcp>, valor: bool) -> Resultado<EstadoMcp> {
    mcp.fijar_solo_lectura(&carpeta(&app)?, valor)?;
    mcp.estado(&LlaveroSistema)
}

#[tauri::command(async)]
pub fn renovar_clave_mcp(mcp: State<'_, Mcp>) -> Resultado<EstadoMcp> {
    mcp.renovar_clave(&LlaveroSistema)?;
    mcp.estado(&LlaveroSistema)
}
