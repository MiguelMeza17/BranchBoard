//! Lo que las herramientas miran del equipo: errores de compilación de Unity y cambios sin enviar.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::cm::{lectura::rama_actual_workspace, Comando};
use crate::diff::{self, LineaDiff};
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::ramas;

const MAX_LOG: u64 = 8 * 1024 * 1024;
const MAX_ERRORES: usize = 50;

fn ruta_log() -> Option<PathBuf> {
    let (variable, resto) = if cfg!(target_os = "windows") {
        ("LOCALAPPDATA", "Unity/Editor/Editor.log")
    } else if cfg!(target_os = "macos") {
        ("HOME", "Library/Logs/Unity/Editor.log")
    } else {
        ("HOME", ".config/unity3d/Editor.log")
    };
    std::env::var_os(variable).map(|base| PathBuf::from(base).join(resto))
}

pub fn errores(estado: &AppState) -> Resultado<Value> {
    estado.exigir_permiso("listar_tareas")?;
    let carpeta = estado.workspace_abierto()?;
    let sin_log = || Error::NoEncontrado("el registro de Unity: abre el proyecto en Unity".into());
    errores_en(&ruta_log().ok_or_else(sin_log)?, &carpeta).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            sin_log()
        } else {
            e.into()
        }
    })
}

fn errores_en(ruta: &Path, carpeta: &Path) -> std::io::Result<Value> {
    let mut archivo = std::fs::File::open(ruta)?;
    let datos = archivo.metadata()?;
    // El proyecto que abrió Unity va al principio; el resultado de compilar, al final.
    let mut principio = Vec::new();
    (&mut archivo).take(64 * 1024).read_to_end(&mut principio)?;
    archivo.seek(SeekFrom::Start(datos.len().saturating_sub(MAX_LOG)))?;
    let mut final_ = Vec::new();
    archivo.take(MAX_LOG).read_to_end(&mut final_)?;

    if !es_de_este_proyecto(&String::from_utf8_lossy(&principio), carpeta) {
        return Ok(json!({
            "estado": "otro proyecto",
            "aviso": "Lo último que se abrió en Unity en este equipo no es este proyecto: ábrelo para saber si compila",
        }));
    }
    let (compilo, lista) = ultima_compilacion(&String::from_utf8_lossy(&final_));
    Ok(json!({
        "estado": match compilo {
            Some(true) => "compila",
            Some(false) => "con errores",
            None => "sin datos",
        },
        "errores": lista,
        "registro_hasta": datos.modified().ok().map(|t| chrono::DateTime::<chrono::Local>::from(t).to_rfc3339()),
        "aviso": "Unity compila cuando la persona vuelve a su ventana: lo editado después de esa hora todavía no cuenta",
    }))
}

fn es_de_este_proyecto(principio: &str, carpeta: &Path) -> bool {
    let limpiar = |r: &str| {
        r.trim()
            .trim_matches('"')
            .replace('\\', "/")
            .trim_start_matches("//?/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    let carpeta = limpiar(&carpeta.to_string_lossy());
    let mut lineas = principio.lines();
    while let Some(l) = lineas.next() {
        if l.trim().eq_ignore_ascii_case("-projectpath") {
            let abierto = limpiar(lineas.next().unwrap_or_default());
            return abierto == carpeta || abierto.starts_with(&format!("{carpeta}/"));
        }
    }
    false
}

/// Si la última compilación salió bien (`None` si no consta) y sus errores, sin repetir.
fn ultima_compilacion(texto: &str) -> (Option<bool>, Vec<String>) {
    let (mut resultado, mut errores): (_, Vec<String>) = (None, Vec::new());
    // Los errores de una compilación van antes o después de su línea "Tundra build failed".
    let mut cerrada = false;
    for l in texto.lines().map(str::trim) {
        if l.contains("Tundra build success") {
            (resultado, cerrada) = (Some(true), false);
            errores.clear();
        } else if l.contains("Tundra build failed") {
            if cerrada {
                errores.clear();
            }
            (resultado, cerrada) = (Some(false), true);
        } else if l.starts_with("[ScriptCompilation] Requested script compilation") {
            errores.clear();
            cerrada = false;
        } else if l.contains(": error CS") {
            resultado = Some(false);
            if !errores.iter().any(|e| e == l) && errores.len() < MAX_ERRORES {
                errores.push(l.to_string());
            }
        }
    }
    (resultado, errores)
}

/// Archivos que Unity VC todavía no conoce (sin los ignorados), relativos a la carpeta.
pub fn sin_agregar(estado: &AppState, carpeta: &Path) -> Resultado<Vec<String>> {
    let texto = Comando::cm()
        .args(["status", "--private", "--xml", "--wkrootrelativepaths"])
        .en(carpeta)
        .exigir_exito(estado)?;
    Ok(ramas::interpretar_pendientes_xml(&texto)?
        .into_iter()
        .map(|a| a.ruta)
        .collect())
}

/// Agrega al control de versiones los que todavía no están. Las carpetas de arriba van primero.
pub fn agregar(estado: &AppState, carpeta: &Path, rutas: &[String]) -> Resultado<()> {
    let mut rutas = rutas.to_vec();
    rutas.sort();
    for ruta in &rutas {
        let completa = ramas::validar_ruta_relativa_workspace(carpeta, ruta)?;
        Comando::cm()
            .args(["add", "--coparent"])
            .arg(completa.to_string_lossy().as_ref())
            .en(carpeta)
            .exigir_exito(estado)?;
    }
    Ok(())
}

/// Lo que cambió en la carpeta un archivo sin enviar, contra lo que tiene la rama.
pub fn comparar_pendiente(
    estado: &AppState,
    carpeta: &Path,
    ruta: &str,
    anterior: Option<&str>,
) -> Resultado<Result<Vec<LineaDiff>, String>> {
    let leer = |r: &Path| -> diff::TextoOMotivo {
        match std::fs::metadata(r) {
            Ok(m) if m.is_dir() => Err("Es una carpeta."),
            Ok(m) if m.len() > diff::MAX_BYTES_TEXTO => {
                Err("El archivo pesa más de 1 MiB: ábrelo directamente en la carpeta del proyecto.")
            }
            Ok(_) => std::fs::read(r)
                .map_err(|_| "No se pudo leer el archivo.")
                .and_then(diff::interpretar_texto),
            // Borrado de la carpeta.
            Err(_) => Ok(String::new()),
        }
    };
    let nueva = leer(&ramas::validar_ruta_relativa_workspace(carpeta, ruta)?);
    let Some(anterior) = anterior else {
        return Ok(diff::comparar_textos(Ok(String::new()), nueva));
    };
    let cs = rama_actual_workspace(estado, carpeta)?
        .changeset
        .ok_or_else(|| Error::Cm("No se supo en qué envío está la carpeta".into()))?;
    let tmp = std::env::temp_dir().join(format!("branchboard-mcp-{}.tmp", crate::eventos::uuid()));
    let bajado = Comando::cm()
        .args(["getfile", &format!("serverpath:/{anterior}#cs:{cs}")])
        .args([&format!("--file={}", tmp.display()), "--raw"])
        .en(carpeta)
        .exigir_exito(estado);
    let vieja = leer(&tmp);
    let _ = std::fs::remove_file(&tmp);
    bajado?;
    Ok(diff::comparar_textos(vieja, nueva))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERROR: &str = "Assets\\Salto.cs(3,1): error CS1002: ; expected";

    #[test]
    fn manda_la_ultima_compilacion() {
        let mal = format!("{ERROR}\n*** Tundra build failed (1.0 seconds)\n{ERROR}\n");
        assert_eq!(ultima_compilacion(&mal), (Some(false), vec![ERROR.into()]));
        let bien = format!("{mal}*** Tundra build success (1.3 seconds), 1 items updated\n");
        assert_eq!(ultima_compilacion(&bien), (Some(true), vec![]));
        assert_eq!(
            ultima_compilacion(&format!("{bien}{mal}")),
            (Some(false), vec![ERROR.into()])
        );
        assert_eq!(ultima_compilacion("Hola"), (None, vec![]));
    }

    #[test]
    fn no_da_los_errores_de_otro_proyecto() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("Editor.log");
        std::fs::write(&log, format!("-projectpath\nD:\\Juegos\\Uno\n{ERROR}\n")).unwrap();
        let v = errores_en(&log, Path::new("d:/juegos/uno")).unwrap();
        assert_eq!(v["estado"], "con errores");
        assert_eq!(v["errores"][0], ERROR);
        let v = errores_en(&log, Path::new("D:/Juegos/Un")).unwrap();
        assert_eq!(v["estado"], "otro proyecto");
        assert!(v.get("errores").is_none());
    }
}
