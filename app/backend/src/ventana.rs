//! Tamaño de la ventana entre una apertura y otra: la primera vez sale maximizada y después como la
//! dejó cada persona al cerrarla. Se guarda por usuario de Windows, junto a los demás ajustes de la app.

use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{LogicalSize, Manager, Runtime, WebviewWindow};

const ARCHIVO: &str = "ventana.json";
/// Los mismos valores de `tauri.conf.json`.
const NORMAL: (f64, f64) = (1280.0, 800.0);
const MINIMO: (f64, f64) = (960.0, 600.0);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Preferencia {
    pub maximizada: bool,
    /// Tamaño cuando no está maximizada.
    pub ancho: f64,
    pub alto: f64,
}

impl Default for Preferencia {
    fn default() -> Self {
        Self {
            maximizada: true,
            ancho: NORMAL.0,
            alto: NORMAL.1,
        }
    }
}

/// Lo guardado en `carpeta`; si falta o está dañado, maximizada.
pub fn leer(carpeta: &Path) -> Preferencia {
    let Some(p) = std::fs::read(carpeta.join(ARCHIVO))
        .ok()
        .and_then(|b| serde_json::from_slice::<Preferencia>(&b).ok())
    else {
        return Preferencia::default();
    };
    Preferencia {
        ancho: p.ancho.max(MINIMO.0),
        alto: p.alto.max(MINIMO.1),
        ..p
    }
}

/// Al cerrarla maximizada se conserva el último tamaño normal, para cuando la persona la reduzca.
pub fn siguiente(anterior: Preferencia, maximizada: bool, tamano: (f64, f64)) -> Preferencia {
    if maximizada {
        Preferencia {
            maximizada,
            ..anterior
        }
    } else {
        Preferencia {
            maximizada,
            ancho: tamano.0,
            alto: tamano.1,
        }
    }
}

pub fn escribir(carpeta: &Path, p: Preferencia) -> std::io::Result<()> {
    std::fs::create_dir_all(carpeta)?;
    std::fs::write(carpeta.join(ARCHIVO), serde_json::to_vec(&p)?)
}

/// Muestra la ventana (nace oculta) como quedó la última vez. Ningún fallo impide mostrarla.
pub fn mostrar<R: Runtime>(ventana: &WebviewWindow<R>, carpeta: Option<&Path>) {
    let p = carpeta.map(leer).unwrap_or_default();
    let _ = ventana.set_size(LogicalSize::new(p.ancho, p.alto));
    let _ = ventana.center();
    if p.maximizada {
        let _ = ventana.maximize();
    }
    let _ = ventana.show();
    let _ = ventana.set_focus();
}

/// Guarda cómo está la ventana. Minimizada no dice nada del tamaño elegido: se deja lo anterior.
pub fn guardar<R: Runtime>(ventana: &WebviewWindow<R>, carpeta: &Path) {
    if ventana.is_minimized().unwrap_or(true) {
        return;
    }
    let (Ok(maximizada), Ok(tamano), Ok(escala)) = (
        ventana.is_maximized(),
        ventana.inner_size(),
        ventana.scale_factor(),
    ) else {
        return;
    };
    let t = tamano.to_logical::<f64>(escala);
    let _ = escribir(
        carpeta,
        siguiente(leer(carpeta), maximizada, (t.width, t.height)),
    );
}

/// [`guardar`] en la carpeta de ajustes de la app.
pub fn recordar<R: Runtime>(ventana: &WebviewWindow<R>) {
    if let Ok(carpeta) = ventana.path().app_config_dir() {
        guardar(ventana, &carpeta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primera_vez_o_archivo_danado_sale_maximizada() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(leer(tmp.path()).maximizada);
        std::fs::write(tmp.path().join(ARCHIVO), "{roto").unwrap();
        assert_eq!(leer(tmp.path()), Preferencia::default());
    }

    #[test]
    fn recuerda_pequena_y_conserva_su_tamano_al_maximizar() {
        let tmp = tempfile::tempdir().unwrap();
        let pequena = siguiente(leer(tmp.path()), false, (1000.0, 700.0));
        escribir(tmp.path(), pequena).unwrap();
        assert_eq!(leer(tmp.path()), pequena);
        assert!(!pequena.maximizada);
        let grande = siguiente(leer(tmp.path()), true, (1920.0, 1040.0));
        assert_eq!(
            (grande.maximizada, grande.ancho, grande.alto),
            (true, 1000.0, 700.0)
        );
    }

    #[test]
    fn nunca_menor_que_el_minimo() {
        let tmp = tempfile::tempdir().unwrap();
        escribir(
            tmp.path(),
            siguiente(Preferencia::default(), false, (10.0, 10.0)),
        )
        .unwrap();
        let p = leer(tmp.path());
        assert_eq!((p.ancho, p.alto), MINIMO);
    }
}
