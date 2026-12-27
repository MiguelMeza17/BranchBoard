//! Servidor MCP (#315): deja que Claude u otra IA compatible lea el proyecto abierto y cree o edite
//! tareas desde el mismo equipo.
//!
//! - `http` — escucha en `127.0.0.1`, exige la clave y rechaza lo que venga de una página web.
//! - `protocolo` — JSON-RPC de MCP (`initialize`, `tools/list`, `tools/call`).
//! - `herramientas` — lo que la IA puede hacer. Cada una llama al mismo código que la interfaz, con el
//!   usuario y el rol de quien tiene la app abierta (`exigir_permiso`).
//!
//! - `acciones` — check-ins, ramas, revisiones, Papelera, sprints y equipo.
//!
//! Apagado por defecto. La IA puede lo mismo que el rol de la persona, cuando ella se lo pide.

mod acciones;
pub mod herramientas;
pub mod http;
pub mod protocolo;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rand::{distributions::Alphanumeric, rngs::OsRng, Rng};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Resultado};
use crate::servidor::pat::Llavero;

/// Puerto fijo: la dirección que se pega en la IA no cambia al reiniciar la app.
pub const PUERTO: u16 = 47315;
/// Evento Tauri: la IA cambió algo y las pantallas deben volver a pedir sus datos.
pub const EVENTO_CAMBIO: &str = "mcp-cambio";

const CUENTA_CLAVE: &str = "mcp-clave";
const ARCHIVO: &str = "mcp.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Ajustes {
    #[serde(default)]
    activo: bool,
}

/// Lo que muestra Ajustes → "Conectar una IA".
#[derive(Clone, Serialize)]
pub struct EstadoMcp {
    pub activo: bool,
    pub url: String,
    /// Solo con el servidor encendido.
    pub clave: Option<String>,
}

/// Quien responde cada mensaje; `None` si era un aviso y no lleva respuesta.
pub type Responder = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Estado del servidor MCP, registrado en Tauri aparte de `AppState`.
#[derive(Default)]
pub struct Mcp {
    servidor: Mutex<Option<http::Servidor>>,
}

impl Mcp {
    pub fn estado(&self, llavero: &impl Llavero) -> Resultado<EstadoMcp> {
        let activo = self.con_servidor(|s| s.is_some());
        Ok(EstadoMcp {
            activo,
            url: format!("http://127.0.0.1:{PUERTO}/mcp"),
            clave: if activo {
                llavero.leer(CUENTA_CLAVE)?
            } else {
                None
            },
        })
    }

    /// Enciende el servidor y lo recuerda para la próxima vez que se abra la app.
    pub fn encender(
        &self,
        carpeta: &Path,
        llavero: &impl Llavero,
        responder: Responder,
    ) -> Resultado<()> {
        let mut servidor = self.servidor.lock().unwrap_or_else(|e| e.into_inner());
        if servidor.is_none() {
            let clave = match llavero.leer(CUENTA_CLAVE)? {
                Some(clave) => clave,
                None => clave_nueva(llavero)?,
            };
            *servidor = Some(http::Servidor::iniciar(PUERTO, clave, responder)?);
        }
        guardar(carpeta, true)
    }

    pub fn apagar(&self, carpeta: &Path) -> Resultado<()> {
        *self.servidor.lock().unwrap_or_else(|e| e.into_inner()) = None;
        guardar(carpeta, false)
    }

    /// Cambia la clave: las IA conectadas con la anterior dejan de entrar.
    pub fn renovar_clave(&self, llavero: &impl Llavero) -> Resultado<()> {
        let servidor = self.servidor.lock().unwrap_or_else(|e| e.into_inner());
        let clave = clave_nueva(llavero)?;
        if let Some(s) = servidor.as_ref() {
            s.cambiar_clave(clave);
        }
        Ok(())
    }

    fn con_servidor<T>(&self, f: impl FnOnce(&Option<http::Servidor>) -> T) -> T {
        f(&self.servidor.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// `true` si quedó encendido la última vez.
pub fn estaba_activo(carpeta: &Path) -> bool {
    std::fs::read_to_string(ruta(carpeta))
        .ok()
        .and_then(|t| serde_json::from_str::<Ajustes>(&t).ok())
        .is_some_and(|a| a.activo)
}

fn ruta(carpeta: &Path) -> PathBuf {
    carpeta.join(ARCHIVO)
}

fn guardar(carpeta: &Path, activo: bool) -> Resultado<()> {
    std::fs::create_dir_all(carpeta)?;
    let texto = serde_json::to_string(&Ajustes { activo })
        .map_err(|e| Error::Interno(format!("no se pudo guardar el ajuste: {e}")))?;
    std::fs::write(ruta(carpeta), texto)?;
    Ok(())
}

fn clave_nueva(llavero: &impl Llavero) -> Resultado<String> {
    let clave: String = OsRng
        .sample_iter(&Alphanumeric)
        .take(43)
        .map(char::from)
        .collect();
    llavero.guardar(CUENTA_CLAVE, &clave)?;
    Ok(clave)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apagado_por_defecto_y_se_recuerda() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(!estaba_activo(tmp.path()));
        guardar(tmp.path(), true).unwrap();
        assert!(estaba_activo(tmp.path()));
        guardar(tmp.path(), false).unwrap();
        assert!(!estaba_activo(tmp.path()));
        std::fs::write(ruta(tmp.path()), "roto").unwrap();
        assert!(!estaba_activo(tmp.path()));
    }
}
