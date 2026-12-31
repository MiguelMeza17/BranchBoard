//! Lo que Windows necesita para mostrar los avisos: el nombre y el ícono de quien avisa, el enlace que
//! abre el clic y el arranque con la sesión. Todo va en el registro del usuario (`HKCU`), sin permisos
//! de administrador, y se quita al apagar los avisos o desinstalar (`instalador/limpiar.nsh`).

use crate::error::{Error, Resultado};

/// Aparte en desarrollo: una compilación de prueba no se queda con los clics de la app instalada.
pub const ESQUEMA: &str = if cfg!(debug_assertions) {
    "branchboard-dev"
} else {
    "branchboard"
};
pub const ID_APP: &str = if cfg!(debug_assertions) {
    "com.branchboard.app.dev"
} else {
    "com.branchboard.app"
};
const ARRANQUE: &str = if cfg!(debug_assertions) {
    "BranchBoard dev"
} else {
    "BranchBoard"
};
/// Argumento con el que Windows la abre al iniciar sesión.
pub const ARG_SEGUNDO_PLANO: &str = "--segundo-plano";

/// Destino del enlace con el que Windows abrió la app, si vino de un aviso.
pub fn destino_de_argumentos<S: AsRef<str>>(args: &[S]) -> Option<String> {
    let prefijo = format!("{ESQUEMA}://");
    args.iter()
        .find_map(|a| a.as_ref().strip_prefix(prefijo.as_str()))
        .and_then(super::destino_valido)
}

fn escapar(texto: &str) -> String {
    texto
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&apos;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn recortar(texto: &str, max: usize) -> String {
    if texto.chars().count() <= max {
        return texto.to_string();
    }
    format!("{}…", texto.chars().take(max).collect::<String>())
}

pub fn xml(aviso: &super::Aviso) -> String {
    let cuerpo = if aviso.cuerpo.trim().is_empty() {
        String::new()
    } else {
        format!("<text>{}</text>", escapar(&recortar(&aviso.cuerpo, 200)))
    };
    format!(
        "<toast activationType=\"protocol\" launch=\"{ESQUEMA}://{}\"><visual><binding template=\"ToastGeneric\"><text>{}</text>{cuerpo}</binding></visual></toast>",
        escapar(&aviso.destino),
        escapar(&recortar(&aviso.titulo, 100)),
    )
}

fn error(e: impl std::fmt::Display) -> Error {
    Error::Interno(format!("Windows no dejó configurar los avisos: {e}"))
}

#[cfg(windows)]
mod sistema {
    use std::path::Path;

    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;

    use super::*;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn exe() -> Resultado<String> {
        Ok(std::env::current_exe()
            .map_err(error)?
            .to_string_lossy()
            .into_owned())
    }

    pub fn mostrar(aviso: &crate::avisos::Aviso) -> Resultado<()> {
        let mostrar = || -> windows::core::Result<()> {
            let documento = XmlDocument::new()?;
            documento.LoadXml(&HSTRING::from(xml(aviso)))?;
            let toast = ToastNotification::CreateToastNotification(&documento)?;
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(ID_APP))?
                .Show(&toast)
        };
        mostrar().map_err(error)
    }

    /// Se repite en cada arranque: si la app cambió de carpeta, el clic abre la de ahora.
    pub fn registrar(carpeta: &Path) -> Resultado<()> {
        let icono = carpeta.join("avisos.png");
        std::fs::create_dir_all(carpeta).map_err(error)?;
        std::fs::write(&icono, include_bytes!("../../icons/128x128.png")).map_err(error)?;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let escribir = || -> std::io::Result<()> {
            let (app, _) =
                hkcu.create_subkey(format!(r"Software\Classes\AppUserModelId\{ID_APP}"))?;
            app.set_value("DisplayName", &"BranchBoard")?;
            app.set_value("IconUri", &icono.to_string_lossy().as_ref())?;
            let (enlace, _) = hkcu.create_subkey(format!(r"Software\Classes\{ESQUEMA}"))?;
            enlace.set_value("", &"URL:BranchBoard")?;
            enlace.set_value("URL Protocol", &"")?;
            Ok(())
        };
        escribir().map_err(error)?;
        let (abrir, _) = hkcu
            .create_subkey(format!(r"Software\Classes\{ESQUEMA}\shell\open\command"))
            .map_err(error)?;
        abrir
            .set_value("", &format!("\"{}\" \"%1\"", exe()?))
            .map_err(error)
    }

    pub fn quitar_registro() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\{ESQUEMA}"));
        let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\AppUserModelId\{ID_APP}"));
    }

    pub fn arrancar_con_windows(activo: bool) -> Resultado<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if activo {
            let (run, _) = hkcu.create_subkey(RUN).map_err(error)?;
            return run
                .set_value(ARRANQUE, &format!("\"{}\" {ARG_SEGUNDO_PLANO}", exe()?))
                .map_err(error);
        }
        let Ok(run) = hkcu.open_subkey_with_flags(RUN, KEY_SET_VALUE) else {
            return Ok(());
        };
        match run.delete_value(ARRANQUE) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(error(e)),
            _ => Ok(()),
        }
    }
}

#[cfg(not(windows))]
mod sistema {
    use std::path::Path;

    use super::*;

    pub fn mostrar(_: &crate::avisos::Aviso) -> Resultado<()> {
        Err(error("solo funciona en Windows"))
    }
    pub fn registrar(_: &Path) -> Resultado<()> {
        Ok(())
    }
    pub fn quitar_registro() {}
    pub fn arrancar_con_windows(_: bool) -> Resultado<()> {
        Ok(())
    }
}

pub use sistema::{arrancar_con_windows, mostrar, quitar_registro, registrar};
