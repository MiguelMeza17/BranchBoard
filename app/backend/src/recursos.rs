//! Archivos de una tarea (scripts, imágenes, audios, videos y modelos 3D): se copian desde el equipo a la
//! carpeta de `Assets` que elija la persona, dentro de la rama de la tarea. Se guardan solo en su equipo; el
//! envío es el de siempre (`hacer_checkin`). Asignar archivos siempre es opcional.
//!
//! La pantalla maneja rutas relativas al workspace (`Assets/Arte/hoja.png`); aquí se valida que no salgan
//! de `Assets`, ni con `..` ni por un enlace.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use image::{DynamicImage, ImageFormat};
use serde::{Deserialize, Serialize};

use crate::cm::lectura::rama_actual_workspace;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::mcp::unity::{agregar, sin_agregar};
use crate::modelo::TipoTarea;
use crate::ramas;
use crate::recorte::{self, Onda, Recorte};

const ASSETS: &str = "Assets";
const MB: u64 = 1024 * 1024;
/// Más elementos no caben en pantalla: se avisa que la lista quedó corta.
const MAX_ELEMENTOS: usize = 2000;
const MAX_ENCONTRADOS: usize = 200;
/// Tope de archivos y carpetas que recorre una búsqueda.
const MAX_RECORRIDOS: usize = 200_000;
/// Para dibujar o recortar se abre la imagen entera: las más pesadas salen con su ícono.
const MAX_IMAGEN_ABIERTA: u64 = 60 * MB;
const MAX_SVG: u64 = 2 * MB;
/// Lo que se muestra de un script; el resto se corta con un aviso.
const MAX_TEXTO: u64 = 512 * 1024;
const MAX_LINEAS: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Clase {
    Imagen,
    Audio,
    Video,
    Script,
    Modelo,
}

impl Clase {
    const TODAS: [Clase; 5] = [
        Clase::Imagen,
        Clase::Audio,
        Clase::Video,
        Clase::Script,
        Clase::Modelo,
    ];

    /// Lo que acepta cada tipo de tarea. **Misma lista en `lib/recursos.ts`**.
    pub fn de_tarea(tipo: TipoTarea) -> &'static [Clase] {
        match tipo {
            TipoTarea::Imagen => &[Clase::Imagen],
            TipoTarea::Audio | TipoTarea::Musica => &[Clase::Audio],
            TipoTarea::Video => &[Clase::Video],
            TipoTarea::Scripting => &[Clase::Script],
            // Un modelo puede llegar con sus texturas sueltas.
            TipoTarea::Modelado3D => &[Clase::Modelo, Clase::Imagen],
            TipoTarea::Animacion => &[Clase::Modelo, Clase::Video],
            _ => &[],
        }
    }

    /// Lo que importa Unity, más `ico`, `svg`, `webp`, `glb` y `gltf`. **Misma lista en `lib/recursos.ts`**.
    pub fn extensiones(self) -> &'static [&'static str] {
        match self {
            Clase::Imagen => &[
                "png", "jpg", "jpeg", "bmp", "gif", "tga", "tif", "tiff", "psd", "exr", "hdr",
                "iff", "ico", "svg", "webp",
            ],
            Clase::Audio => &["mp3", "ogg", "wav", "aif", "aiff", "mod", "it", "s3m", "xm"],
            Clase::Video => &[
                "mp4", "mov", "webm", "m4v", "avi", "wmv", "asf", "mpg", "mpeg", "ogv", "dv",
            ],
            Clase::Script => &[
                "cs", "shader", "hlsl", "cginc", "cg", "glslinc", "compute", "raytrace", "asmdef",
                "asmref", "uxml", "uss", "tss",
            ],
            // `mtl`: los materiales de un `.obj`.
            Clase::Modelo => &["fbx", "obj", "mtl", "dae", "blend", "glb", "gltf"],
        }
    }

    fn de_nombre(nombre: &str) -> Option<Self> {
        let ext = extension(nombre);
        Self::TODAS
            .into_iter()
            .find(|c| c.extensiones().contains(&ext.as_str()))
    }

    fn tamano_maximo(self) -> u64 {
        match self {
            Clase::Imagen => 100 * MB,
            Clase::Audio => 500 * MB,
            Clase::Video => 2048 * MB,
            Clase::Script => 10 * MB,
            Clase::Modelo => 1024 * MB,
        }
    }
}

/// Un archivo o carpeta de `Assets`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElementoAssets {
    pub nombre: String,
    /// Relativa al workspace: `Assets/Arte/hoja.png`.
    pub ruta: String,
    pub es_carpeta: bool,
    pub clase: Option<Clase>,
    pub tamano: u64,
    /// Milisegundos; la pantalla lo usa para no repetir miniaturas viejas.
    pub modificado: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListaAssets {
    pub elementos: Vec<ElementoAssets>,
    /// Había más de los que se muestran.
    pub recortada: bool,
}

/// Archivo del equipo que se puede asignar.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchivoRevisado {
    pub origen: String,
    pub nombre: String,
    pub clase: Clase,
    pub tamano: u64,
    pub ancho: Option<u32>,
    pub alto: Option<u32>,
    /// Por qué no se puede recortar; `None` si se puede (solo imágenes y audios).
    pub sin_recorte: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TextoScript {
    pub texto: String,
    /// Por qué no se ve completo o se ve distinto.
    pub aviso: Option<String>,
    /// Clases que heredan de `MonoBehaviour`: Unity pide que el archivo se llame como ellas.
    pub clases: Vec<String>,
    /// Solo si se ve completo y se puede guardar con su misma codificación.
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "estado", rename_all = "lowercase")]
pub enum Asignacion {
    Guardado {
        ruta: String,
    },
    /// Ya hay un archivo con ese nombre: no se tocó nada. `sugerido` está libre.
    Existe {
        ruta: String,
        sugerido: String,
    },
}

/// Lo que se guarda, elegido en la pantalla.
#[derive(Debug, Clone, Deserialize)]
pub struct DatosAsignacion {
    pub tarea_id: String,
    pub origen: String,
    /// `Assets/…`
    pub carpeta: String,
    pub nombre: Option<String>,
    #[serde(default)]
    pub reemplazar: bool,
    pub recorte: Option<Recorte>,
    /// El script como quedó al editarlo; sin esto se copia el original.
    #[serde(default)]
    pub texto: Option<String>,
}

// ---------- Rutas ----------

fn extension(nombre: &str) -> String {
    Path::new(nombre)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Lo que Unity no importa: ocultos, terminados en `~` y los `.meta`.
fn oculto(nombre: &str) -> bool {
    nombre.starts_with('.') || nombre.ends_with('~') || extension(nombre) == "meta"
}

/// `Assets` del workspace, sin enlaces.
fn raiz(workspace: &Path) -> Resultado<PathBuf> {
    let base = fs::canonicalize(workspace)?;
    let assets = fs::canonicalize(base.join(ASSETS)).map_err(|_| {
        Error::Validacion("Tu carpeta del proyecto no tiene una carpeta Assets".into())
    })?;
    if !assets.starts_with(&base) || !assets.is_dir() {
        return Err(fuera());
    }
    Ok(assets)
}

fn fuera() -> Error {
    Error::Validacion("Solo se puede usar la carpeta Assets del proyecto".into())
}

/// Ruta real de `relativa` (`Assets/…`), que tiene que existir dentro de `Assets`.
fn dentro_de_assets(workspace: &Path, relativa: &str) -> Resultado<PathBuf> {
    let assets = raiz(workspace)?;
    let completa = ramas::validar_ruta_relativa_workspace(workspace, relativa)?;
    let real = fs::canonicalize(&completa)
        .map_err(|_| Error::NoEncontrado(format!("{relativa} en tu carpeta del proyecto")))?;
    if !real.starts_with(&assets) {
        return Err(fuera());
    }
    Ok(real)
}

/// `Assets/…` de una ruta real que ya se sabe que está dentro.
fn relativa(assets: &Path, real: &Path) -> String {
    let resto = real.strip_prefix(assets).unwrap_or(real);
    std::iter::once(ASSETS.to_string())
        .chain(
            resto
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned()),
        )
        .collect::<Vec<_>>()
        .join("/")
}

/// El archivo que se quiere ver: uno de `Assets` o, con `del_equipo`, uno que se va a asignar.
fn archivo_visible(
    estado: &AppState,
    ruta: &str,
    del_equipo: bool,
    clases: &[Clase],
) -> Resultado<PathBuf> {
    if !Clase::de_nombre(ruta).is_some_and(|c| clases.contains(&c)) {
        return Err(Error::Validacion("Ese archivo no se puede ver aquí".into()));
    }
    if del_equipo {
        return Ok(revisar_origen(ruta, clases)?.0);
    }
    let real = dentro_de_assets(&estado.workspace_abierto()?, ruta)?;
    if !real.is_file() {
        return Err(Error::Validacion("Eso es una carpeta".into()));
    }
    Ok(real)
}

fn validar_nombre(nombre: &str) -> Resultado<()> {
    let base = nombre.split('.').next().unwrap_or_default().to_uppercase();
    let reservado = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.ends_with(|c: char| c.is_ascii_digit()));
    if nombre.trim() != nombre
        || nombre.is_empty()
        || nombre.chars().count() > 150
        || nombre.contains(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        || nombre.ends_with('.')
        || reservado
        || oculto(nombre)
    {
        return Err(Error::Validacion(format!(
            "\"{nombre}\" no sirve como nombre de archivo"
        )));
    }
    Ok(())
}

// ---------- Formatos ----------

fn exigir_formato(nombre: &str, clases: &[Clase]) -> Resultado<Clase> {
    Clase::de_nombre(nombre)
        .filter(|c| clases.contains(c))
        .ok_or_else(|| {
            let aceptadas: Vec<&str> = clases
                .iter()
                .flat_map(|c| c.extensiones())
                .copied()
                .collect();
            Error::Validacion(format!(
                "\"{nombre}\" no va en esta tarea. Se aceptan: {}",
                aceptadas.join(", ")
            ))
        })
}

/// Si el comienzo del archivo corresponde a su extensión: un programa renombrado a `.png` no pasa.
fn contenido_corresponde(ext: &str, b: &[u8]) -> bool {
    let en = |i: usize, firma: &[u8]| b.get(i..i + firma.len()) == Some(firma);
    // En UTF-16 (con su marca) hay ceros; en lo demás, un cero es de un archivo binario.
    let es_texto = || en(0, b"\xff\xfe") || en(0, b"\xfe\xff") || !b.contains(&0);
    let contiene = |t: &str| String::from_utf8_lossy(b).to_lowercase().contains(t);
    match ext {
        "png" => en(0, b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => en(0, b"\xff\xd8\xff"),
        "bmp" => en(0, b"BM"),
        "gif" => en(0, b"GIF8"),
        // Sin firma: tipo de imagen y profundidad de color válidos.
        "tga" => {
            b.len() > 18
                && b[1] <= 1
                && matches!(b[2], 1 | 2 | 3 | 9 | 10 | 11)
                && matches!(b[16], 8 | 15 | 16 | 24 | 32)
        }
        "tif" | "tiff" => en(0, b"II*\0") || en(0, b"MM\0*"),
        "psd" => en(0, b"8BPS"),
        "exr" => en(0, b"\x76\x2f\x31\x01"),
        "hdr" => en(0, b"#?"),
        "iff" => en(0, b"FORM"),
        "ico" => en(0, b"\0\0\x01\0"),
        "svg" => contiene("<svg"),
        "webp" => en(0, b"RIFF") && en(8, b"WEBP"),
        "mp3" => en(0, b"ID3") || (b.len() > 1 && b[0] == 0xff && b[1] & 0xe0 == 0xe0),
        "ogg" | "ogv" => en(0, b"OggS"),
        "wav" => (en(0, b"RIFF") || en(0, b"RF64")) && en(8, b"WAVE"),
        "aif" | "aiff" => en(0, b"FORM") && (en(8, b"AIFF") || en(8, b"AIFC")),
        "mod" => b
            .get(1080..1084)
            .is_some_and(|t| t.iter().all(|c| c.is_ascii_graphic())),
        "it" => en(0, b"IMPM"),
        "s3m" => en(44, b"SCRM"),
        "xm" => en(0, b"Extended Module: "),
        "mp4" | "m4v" | "mov" => [
            b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot",
        ]
        .iter()
        .any(|f| en(4, *f)),
        "webm" => en(0, b"\x1a\x45\xdf\xa3"),
        "avi" => en(0, b"RIFF") && en(8, b"AVI "),
        "wmv" | "asf" => en(0, b"\x30\x26\xb2\x75"),
        "mpg" | "mpeg" => en(0, b"\0\0\x01") || en(0, b"\x47"),
        "dv" => en(0, b"\x1f\x07"),
        "fbx" => en(0, b"Kaydara FBX Binary") || (es_texto() && contiene("fbx")),
        "glb" => en(0, b"glTF"),
        "gltf" => es_texto() && contiene("{"),
        "dae" => es_texto() && contiene("<collada"),
        // Blender guarda comprimido (gzip o zstd) o sin comprimir.
        "blend" => en(0, b"BLENDER") || en(0, b"\x1f\x8b") || en(0, b"\x28\xb5\x2f\xfd"),
        "obj" | "mtl" => !b.is_empty() && es_texto(),
        _ => Clase::Script.extensiones().contains(&ext) && es_texto(),
    }
}

/// Por qué no se puede recortar, y las medidas si es una imagen que se puede abrir.
fn revisar_recorte(
    ruta: &Path,
    clase: Clase,
    inicio: &[u8],
) -> (Option<String>, Option<(u32, u32)>) {
    let ext = extension(&ruta.to_string_lossy());
    let no_abre = || {
        Some(format!(
            "BranchBoard no puede abrir .{ext}: se guarda sin recortar"
        ))
    };
    match clase {
        Clase::Audio if !matches!(ext.as_str(), "mp3" | "ogg" | "wav") => (no_abre(), None),
        Clase::Imagen => {
            let formato = recorte::formato_imagen(&ext);
            let Some(medidas) = formato.and_then(|f| recorte::dimensiones(ruta, f).ok()) else {
                return match ext.as_str() {
                    "svg" => (Some("Un .svg es un dibujo sin píxeles".into()), None),
                    _ => (no_abre(), None),
                };
            };
            let contiene = |t: &[u8]| inicio.windows(t.len()).any(|v| v == t);
            let animada = match ext.as_str() {
                "gif" => true,
                "png" => contiene(b"acTL"),
                "webp" => contiene(b"ANIM"),
                _ => false,
            };
            let pesada = fs::metadata(ruta).map_or(true, |m| m.len() > MAX_IMAGEN_ABIERTA);
            let motivo = if animada {
                Some("Puede tener animación: se guarda sin recortar")
            } else if ext == "ico" {
                Some("Un .ico trae varios tamaños: se guarda sin recortar")
            } else if pesada {
                Some("Pesa demasiado para recortarla aquí")
            } else {
                None
            };
            (motivo.map(String::from), Some(medidas))
        }
        _ => (None, None),
    }
}

/// Comprueba que `origen` sea un archivo de alguna de las `clases` y devuelve su ruta real.
fn revisar_origen(origen: &str, clases: &[Clase]) -> Resultado<(PathBuf, ArchivoRevisado)> {
    let real = fs::canonicalize(Path::new(origen.trim()))
        .map_err(|_| Error::NoEncontrado(format!("el archivo {origen}")))?;
    let nombre = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let meta = fs::metadata(&real)?;
    if !meta.is_file() {
        return Err(Error::Validacion(format!(
            "\"{nombre}\" es una carpeta: elige los archivos"
        )));
    }
    let clase = exigir_formato(&nombre, clases)?;
    if meta.len() > clase.tamano_maximo() {
        return Err(Error::Validacion(format!(
            "\"{nombre}\" pesa más de {} MB",
            clase.tamano_maximo() / MB
        )));
    }
    let mut inicio = Vec::new();
    File::open(&real)?.take(4096).read_to_end(&mut inicio)?;
    if !contenido_corresponde(&extension(&nombre), &inicio) {
        return Err(Error::Validacion(format!(
            "\"{nombre}\" está dañado o no es de verdad un archivo .{}",
            extension(&nombre)
        )));
    }
    let (sin_recorte, medidas) = revisar_recorte(&real, clase, &inicio);
    let revisado = ArchivoRevisado {
        origen: sin_prefijo(&real),
        tamano: meta.len(),
        nombre,
        clase,
        ancho: medidas.map(|m| m.0),
        alto: medidas.map(|m| m.1),
        sin_recorte,
    };
    Ok((real, revisado))
}

/// Sin el `\\?\` que pone `canonicalize` en Windows.
fn sin_prefijo(ruta: &Path) -> String {
    let texto = ruta.to_string_lossy();
    match texto.strip_prefix(r"\\?\") {
        Some(r) if !r.starts_with("UNC\\") => r.to_string(),
        _ => texto.into_owned(),
    }
}

// ---------- Leer Assets ----------

fn milisegundos(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn elemento(assets: &Path, entrada: &fs::DirEntry) -> Option<ElementoAssets> {
    let nombre = entrada.file_name().to_string_lossy().into_owned();
    // Los enlaces no se siguen: podrían salir de Assets o dar vueltas.
    if oculto(&nombre) || entrada.file_type().ok()?.is_symlink() {
        return None;
    }
    let meta = entrada.metadata().ok()?;
    let clase = if meta.is_dir() {
        None
    } else {
        Clase::de_nombre(&nombre)
    };
    Some(ElementoAssets {
        ruta: relativa(assets, &entrada.path()),
        es_carpeta: meta.is_dir(),
        clase,
        tamano: if meta.is_dir() { 0 } else { meta.len() },
        modificado: milisegundos(&meta),
        nombre,
    })
}

fn ordenar(elementos: &mut [ElementoAssets]) {
    elementos.sort_by_cached_key(|e| (!e.es_carpeta, simple(&e.nombre)));
}

/// Minúsculas y sin tildes, para buscar y ordenar.
fn simple(texto: &str) -> String {
    texto
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c => c,
        })
        .collect()
}

pub fn listar(workspace: &Path, carpeta: &str) -> Resultado<ListaAssets> {
    let assets = raiz(workspace)?;
    let real = dentro_de_assets(workspace, carpeta)?;
    let mut elementos: Vec<_> = fs::read_dir(&real)?
        .flatten()
        .filter_map(|e| elemento(&assets, &e))
        .collect();
    ordenar(&mut elementos);
    let recortada = elementos.len() > MAX_ELEMENTOS;
    elementos.truncate(MAX_ELEMENTOS);
    Ok(ListaAssets {
        elementos,
        recortada,
    })
}

/// Carpetas, y archivos de las `clases`, cuyo nombre contiene `texto`. Primero las menos profundas.
pub fn buscar(workspace: &Path, texto: &str, clases: &[Clase]) -> Resultado<ListaAssets> {
    let assets = raiz(workspace)?;
    let buscado = simple(texto.trim());
    let mut elementos = Vec::new();
    let mut recortada = false;
    let mut recorridos = 0;
    let mut nivel = vec![assets.clone()];
    'todo: while !buscado.is_empty() && !nivel.is_empty() {
        let mut siguiente = Vec::new();
        for carpeta in nivel {
            // Una carpeta que no se puede leer no impide buscar en las demás.
            for entrada in fs::read_dir(&carpeta).into_iter().flatten().flatten() {
                recorridos += 1;
                if recorridos > MAX_RECORRIDOS || elementos.len() >= MAX_ENCONTRADOS {
                    recortada = true;
                    break 'todo;
                }
                let nombre = entrada.file_name().to_string_lossy().into_owned();
                let Ok(tipo) = entrada.file_type() else {
                    continue;
                };
                if oculto(&nombre) || tipo.is_symlink() {
                    continue;
                }
                if tipo.is_dir() {
                    siguiente.push(entrada.path());
                }
                if (tipo.is_dir() || exigir_formato(&nombre, clases).is_ok())
                    && simple(&nombre).contains(&buscado)
                {
                    elementos.extend(elemento(&assets, &entrada));
                }
            }
        }
        nivel = siguiente;
    }
    ordenar(&mut elementos);
    Ok(ListaAssets {
        elementos,
        recortada,
    })
}

/// La imagen reducida a `lado` como `data:` URL; `None` si aquí no se puede dibujar (p. ej. un `.psd`).
fn miniatura(ruta: &Path, lado: u32) -> Option<String> {
    let ext = extension(&ruta.to_string_lossy());
    let peso = fs::metadata(ruta).ok()?.len();
    if ext == "svg" {
        // En un `<img>` un SVG no puede ejecutar nada ni cargar otros archivos.
        let bytes = (peso <= MAX_SVG).then(|| fs::read(ruta).ok())??;
        return Some(format!("data:image/svg+xml;base64,{}", B64.encode(bytes)));
    }
    let formato = recorte::formato_imagen(&ext)?;
    if peso > MAX_IMAGEN_ABIERTA {
        return None;
    }
    let (imagen, _) = recorte::abrir_imagen(ruta, formato).ok()?;
    let lado = lado.clamp(32, 2048);
    // Un ícono pequeño no se agranda: se vería borroso.
    let chica = if imagen.width() > lado || imagen.height() > lado {
        imagen.thumbnail(lado, lado)
    } else {
        imagen
    };
    let mut png = Vec::new();
    // El PNG no guarda los 32 bits por color de algunos TIFF.
    DynamicImage::ImageRgba8(chica.to_rgba8())
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .ok()?;
    Some(format!("data:image/png;base64,{}", B64.encode(png)))
}

// ---------- Modelos ----------

/// Un modelo más pesado no se abre para verlo, así que tampoco se buscan sus texturas.
const MAX_MODELO_VISTO: u64 = 250 * MB;
/// Carpetas y archivos que se miran, para no recorrer un disco entero.
const MAX_CERCANOS: usize = 5000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParteModelo {
    pub nombre: String,
    pub ruta: String,
}

/// Nombres de archivo que aparecen en `bytes` con una extensión de imagen o `.mtl`, en minúsculas. Sirve
/// igual para los formatos de texto y los binarios: ahí las rutas también van escritas tal cual.
fn nombres_citados(bytes: &[u8]) -> Vec<String> {
    let corta = |b: u8| b < 0x20 || b"\"'<>|*?/\\".contains(&b);
    let mut citados = Vec::new();
    for (i, _) in bytes.iter().enumerate().filter(|(_, b)| **b == b'.') {
        let resto = &bytes[i + 1..];
        let largo = resto
            .iter()
            .take(5)
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        let Ok(ext) = std::str::from_utf8(&resto[..largo]) else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if ext != "mtl" && !Clase::Imagen.extensiones().contains(&ext.as_str()) {
            continue;
        }
        let desde = bytes[i.saturating_sub(255)..i]
            .iter()
            .rposition(|b| corta(*b))
            .map_or(i.saturating_sub(255), |p| i.saturating_sub(255) + p + 1);
        let base = String::from_utf8_lossy(&bytes[desde..i]).to_lowercase();
        // En `.gltf` y `.dae` los espacios y las tildes pueden venir como en una dirección web.
        let base = percent_encoding::percent_decode_str(&base)
            .decode_utf8()
            .map(|t| t.to_lowercase())
            .unwrap_or(base.clone());
        let nombre = format!("{base}.{ext}");
        if !citados.contains(&nombre) {
            citados.push(nombre);
        }
        if citados.len() >= 1000 {
            break;
        }
    }
    citados
}

/// En un `.mtl` el nombre va suelto después de otras palabras: `map_Kd -s 1 1 1 ladrillo viejo.png`.
fn lo_cita(citado: &str, nombre: &str) -> bool {
    citado
        .strip_suffix(nombre)
        .is_some_and(|antes| antes.is_empty() || antes.ends_with([' ', '\t']))
}

/// Archivos de la carpeta del modelo (hasta dos niveles adentro), de la que la contiene y de las vecinas.
fn cercanos(modelo: &Path) -> Vec<PathBuf> {
    fn mirar(carpeta: &Path, niveles: usize, vistos: &mut Vec<PathBuf>) {
        let Ok(entradas) = fs::read_dir(carpeta) else {
            return;
        };
        let mut dentro = Vec::new();
        for e in entradas.flatten() {
            if vistos.len() >= MAX_CERCANOS {
                return;
            }
            // `file_type` no sigue enlaces: uno podría salir de `Assets`.
            match e.file_type() {
                Ok(t) if t.is_dir() => dentro.push(e.path()),
                Ok(t) if t.is_file() => vistos.push(e.path()),
                _ => {}
            }
        }
        if niveles > 0 {
            dentro.iter().for_each(|d| mirar(d, niveles - 1, vistos));
        }
    }
    let mut vistos = Vec::new();
    if let Some(propia) = modelo.parent() {
        mirar(propia, 2, &mut vistos);
        if let Some(arriba) = propia.parent() {
            mirar(arriba, 1, &mut vistos);
        }
    }
    vistos
}

fn partes_modelo(modelo: &Path, assets: Option<&Path>) -> Resultado<Vec<ParteModelo>> {
    if fs::metadata(modelo)?.len() > MAX_MODELO_VISTO {
        return Ok(Vec::new());
    }
    let cerca = cercanos(modelo);
    let mut citados = nombres_citados(&fs::read(modelo)?);
    let mut partes: Vec<ParteModelo> = Vec::new();
    // Dos vueltas: los `.mtl` que nombra el modelo nombran a su vez las texturas.
    for _ in 0..2 {
        let mut nuevos = Vec::new();
        for c in &cerca {
            // Fuera de `Assets` (la carpeta de arriba de un modelo en la raíz) no se mira.
            if assets.is_some_and(|a| !c.starts_with(a)) || c == modelo {
                continue;
            }
            let nombre = c.file_name().unwrap_or_default().to_string_lossy();
            let bajo = nombre.to_lowercase();
            // La primera que se encuentra es la más cercana.
            if partes.iter().any(|p| p.nombre.to_lowercase() == bajo)
                || !citados.iter().any(|x| lo_cita(x, &bajo))
            {
                continue;
            }
            if bajo.ends_with(".mtl") && fs::metadata(c)?.len() <= 10 * MB {
                nuevos.extend(nombres_citados(&fs::read(c)?));
            }
            partes.push(ParteModelo {
                ruta: assets.map_or_else(|| sin_prefijo(c), |a| relativa(a, c)),
                nombre: nombre.into_owned(),
            });
        }
        if nuevos.is_empty() {
            break;
        }
        citados.extend(nuevos);
    }
    Ok(partes)
}

// ---------- Scripts ----------

/// Cómo están escritas las letras de un script: al guardarlo editado queda igual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codificacion {
    Utf8,
    Utf16Le,
    Utf16Be,
    /// La que usaba Visual Studio en Windows antes de UTF-8.
    Windows1252,
}

/// El texto sin su marca inicial (BOM), lo que ocupa la marca y la codificación.
fn decodificar(bytes: &[u8]) -> Option<(String, usize, Codificacion)> {
    let utf16 = match bytes {
        [0xff, 0xfe, ..] => Some(Codificacion::Utf16Le),
        [0xfe, 0xff, ..] => Some(Codificacion::Utf16Be),
        _ => None,
    };
    match (crate::diff::interpretar_texto(bytes.to_vec()), utf16) {
        (Ok(texto), Some(c)) => Some((texto, 2, c)),
        (Ok(texto), None) => {
            let marca = bytes.len() - texto.len();
            Some((texto, marca, Codificacion::Utf8))
        }
        (Err(_), None) if !bytes.contains(&0) => {
            let (texto, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            Some((texto.into_owned(), 0, Codificacion::Windows1252))
        }
        _ => None,
    }
}

fn codificar(texto: &str, codificacion: Codificacion) -> Resultado<Vec<u8>> {
    Ok(match codificacion {
        Codificacion::Utf8 => texto.as_bytes().to_vec(),
        Codificacion::Utf16Le => texto.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        Codificacion::Utf16Be => texto.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        Codificacion::Windows1252 => {
            let cabe = |t: &str| !encoding_rs::WINDOWS_1252.encode(t).2;
            if !cabe(texto) {
                let c = texto.chars().find(|c| !cabe(&c.to_string()));
                return Err(Error::Validacion(format!(
                    "Este archivo no está en UTF-8 y no admite \"{}\": quítalo para guardarlo",
                    c.unwrap_or_default()
                )));
            }
            encoding_rs::WINDOWS_1252.encode(texto).0.into_owned()
        }
    })
}

/// Cada línea con su salto (`\r\n`, `\n` o `\r`); la última no lleva.
fn lineas_con_salto(texto: &str) -> Vec<(&str, &str)> {
    let mut lineas = Vec::new();
    let mut resto = texto;
    while let Some(i) = resto.find(['\r', '\n']) {
        let largo = if resto[i..].starts_with("\r\n") { 2 } else { 1 };
        lineas.push((&resto[..i], &resto[i..i + largo]));
        resto = &resto[i + largo..];
    }
    lineas.push((resto, ""));
    lineas
}

/// `editado` (que llega con `\n`) con los saltos de `original`. Si estaban mezclados, lo que no se tocó
/// conserva el suyo y las líneas nuevas llevan el más usado: así el envío solo muestra lo que se editó.
fn con_sus_saltos(original: &str, editado: &str) -> String {
    let antes = lineas_con_salto(original);
    let ahora: Vec<&str> = lineas_con_salto(editado).iter().map(|l| l.0).collect();
    let cuantos = |s: &str| antes.iter().filter(|l| l.1 == s).count();
    let mut usual = "\r\n";
    for s in ["\n", "\r"] {
        if cuantos(s) > cuantos(usual) {
            usual = s;
        }
    }
    let menor = antes.len().min(ahora.len());
    let inicio = (0..menor).take_while(|&i| antes[i].0 == ahora[i]).count();
    let fin = (1..=menor - inicio)
        .take_while(|&i| antes[antes.len() - i].0 == ahora[ahora.len() - i])
        .count();
    let mut salida = String::with_capacity(editado.len() + ahora.len());
    for (i, linea) in ahora.iter().enumerate() {
        salida.push_str(linea);
        if i + 1 == ahora.len() {
            break;
        }
        let suya = if i < inicio || antes.len() == ahora.len() {
            Some(i)
        } else if i >= ahora.len() - fin {
            Some(antes.len() - (ahora.len() - i))
        } else {
            None
        };
        let salto = suya.map_or("", |k| antes[k].1);
        salida.push_str(if salto.is_empty() { usual } else { salto });
    }
    salida
}

/// Lo que se guarda de un script editado: con la codificación, la marca y los saltos de línea del original.
fn script_editado(origen: &Path, texto: &str) -> Resultado<Vec<u8>> {
    // Uno que se vio cortado no se puede guardar desde la pantalla: se perdería el resto.
    if !leer_script(origen)?.editable {
        return Err(Error::Validacion(
            "Ese archivo no se puede editar aquí".into(),
        ));
    }
    if texto.contains('\0') {
        return Err(Error::Validacion(
            "El código tiene un carácter que no es texto".into(),
        ));
    }
    let original = fs::read(origen)?;
    let (antes, marca, codificacion) = decodificar(&original)
        .ok_or_else(|| Error::Validacion("Ese archivo no se puede editar aquí".into()))?;
    let mut bytes = original[..marca].to_vec();
    bytes.extend(codificar(&con_sus_saltos(&antes, texto), codificacion)?);
    if bytes.len() as u64 > Clase::Script.tamano_maximo() {
        return Err(Error::Validacion(format!(
            "El código pesa más de {} MB",
            Clase::Script.tamano_maximo() / MB
        )));
    }
    Ok(bytes)
}

fn leer_script(ruta: &Path) -> Resultado<TextoScript> {
    let mut bytes = Vec::new();
    File::open(ruta)?
        .take(MAX_TEXTO + 1)
        .read_to_end(&mut bytes)?;
    let mut cortado = bytes.len() as u64 > MAX_TEXTO;
    bytes.truncate(MAX_TEXTO as usize);
    let mut aviso = None;
    let mut editable = true;
    let mut leido = crate::diff::interpretar_texto(bytes.clone());
    // El corte pudo caer en la mitad de una letra.
    for quitar in 1..=3 {
        if cortado && leido.is_err() {
            leido = crate::diff::interpretar_texto(bytes[..bytes.len() - quitar].to_vec());
        }
    }
    let mut texto = leido.unwrap_or_else(|_| match decodificar(&bytes) {
        Some((texto, _, _)) => {
            aviso = Some(
                "No está en UTF-8: si alguna letra se ve mal, no la cambies. Se guarda con su misma codificación"
                    .into(),
            );
            texto
        }
        None => {
            editable = false;
            aviso = Some(
                "Algunas letras no se pueden leer, así que no se puede editar aquí. Se guarda tal cual"
                    .into(),
            );
            String::from_utf8_lossy(&bytes).into_owned()
        }
    });
    if cortado {
        texto.truncate(texto.rfind('\n').unwrap_or(texto.len()));
    }
    let fin = texto.match_indices('\n').nth(MAX_LINEAS - 1).map(|f| f.0);
    if let Some(fin) = fin.filter(|f| f + 1 < texto.len()) {
        texto.truncate(fin);
        cortado = true;
    }
    if cortado {
        aviso = Some(format!(
            "Es muy largo: aquí se ven las primeras {} líneas y no se puede editar. Se guarda completo",
            texto.lines().count()
        ));
    }
    let clases = if extension(&ruta.to_string_lossy()) == "cs" {
        clases_unity(&texto)
    } else {
        Vec::new()
    };
    Ok(TextoScript {
        texto,
        aviso,
        clases,
        editable: editable && !cortado,
    })
}

/// El código sin comentarios ni textos entre comillas.
fn solo_codigo(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(c) = resto.chars().next() {
        let largo = if resto.starts_with("//") {
            resto.find('\n').unwrap_or(resto.len())
        } else if let Some(dentro) = resto.strip_prefix("/*") {
            dentro.find("*/").map_or(resto.len(), |i| i + 4)
        } else if c == '"' {
            let mut escapado = false;
            resto[1..]
                .char_indices()
                .find(|(_, x)| {
                    let cierra = matches!(x, '"' | '\n') && !escapado;
                    escapado = *x == '\\' && !escapado;
                    cierra
                })
                .map_or(resto.len(), |(i, _)| i + 2)
        } else {
            salida.push(c);
            resto = &resto[c.len_utf8()..];
            continue;
        };
        salida.push(' ');
        resto = &resto[largo..];
    }
    salida
}

/// Clases que heredan directamente de `MonoBehaviour` (las abstractas no se ponen en objetos).
fn clases_unity(texto: &str) -> Vec<String> {
    let codigo = solo_codigo(texto);
    let mut clases = Vec::new();
    // Una declaración va desde la llave o el punto y coma anterior hasta su `{`.
    for trozo in codigo.split(['{', '}', ';', ']']) {
        let Some((antes, despues)) = trozo.split_once("class ") else {
            continue;
        };
        let Some((nombre, bases)) = despues.split_once(':') else {
            continue;
        };
        let nombre = nombre.trim();
        let hereda = bases
            .split(|c: char| c == ',' || c.is_whitespace())
            .any(|b| b.rsplit('.').next() == Some("MonoBehaviour"));
        if hereda
            && !antes.split_whitespace().any(|p| p == "abstract")
            && nombre.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            clases.push(nombre.to_string());
        }
    }
    clases
}

// ---------- Guardar ----------

/// Nombre libre en `carpeta`: `hoja 2.png`, `hoja 3.png`… En scripts sin espacio: es también una clase.
fn nombre_libre(carpeta: &Path, nombre: &str, clase: Clase) -> String {
    let ext = Path::new(nombre)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let base = nombre.strip_suffix(&ext).unwrap_or(nombre);
    let espacio = if clase == Clase::Script { "" } else { " " };
    (2..)
        .map(|n| format!("{base}{espacio}{n}{ext}"))
        .find(|n| fs::symlink_metadata(carpeta.join(n)).is_err())
        .unwrap_or_default()
}

fn copiar_entero(origen: &Path, salida: &mut File) -> Resultado<()> {
    let copiados = std::io::copy(&mut File::open(origen)?, salida)?;
    if copiados != fs::metadata(origen)?.len() {
        return Err(Error::Archivos(
            "el archivo cambió mientras se copiaba; vuelve a intentarlo".into(),
        ));
    }
    Ok(())
}

fn escribir_recorte(origen: &Path, recorte: Recorte, salida: &mut File) -> Resultado<()> {
    match recorte {
        Recorte::Imagen { x, y, ancho, alto } => {
            let formato = recorte::formato_imagen(&extension(&origen.to_string_lossy()))
                .ok_or_else(|| Error::Validacion("Esa imagen no se puede recortar".into()))?;
            recorte::recortar_imagen(origen, formato, (x, y, ancho, alto), salida)
        }
        Recorte::Audio { desde, hasta } => recorte::recortar_audio(origen, desde, hasta, salida),
    }
}

/// Deja en `destino` lo que escriba `escribir` y devuelve los archivos nuevos, para poder deshacerlo. Uno
/// nuevo lleva su `.meta` con un identificador propio: sin él, cada equipo generaría uno distinto y se
/// perderían las referencias. Al reemplazar, el `.meta` que ya está no se toca.
fn poner(
    destino: &Path,
    reemplazar: bool,
    escribir: impl FnOnce(&mut File) -> Resultado<()>,
) -> Resultado<Vec<PathBuf>> {
    let carpeta = destino.parent().ok_or_else(fuera)?;
    // Unity no importa lo que empieza con punto: nunca ve un archivo a medias.
    let temporal = carpeta.join(format!(".branchboard-{}.tmp", crate::eventos::uuid()));
    let mut nuevos = Vec::new();
    let hecho = (|| -> Resultado<()> {
        let mut salida = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporal)?;
        escribir(&mut salida)?;
        salida.sync_all()?;
        drop(salida);
        if reemplazar {
            fs::rename(&temporal, destino)?;
            return Ok(());
        }
        // Un enlace duro falla si el nombre ya existe: nadie se sobrescribe por llegar al tiempo.
        if fs::hard_link(&temporal, destino).is_err() {
            if fs::symlink_metadata(destino).is_ok() {
                return Err(Error::Validacion(
                    "Acaba de aparecer otro archivo con ese nombre: vuelve a intentarlo".into(),
                ));
            }
            fs::rename(&temporal, destino)?;
        }
        nuevos.push(destino.to_path_buf());
        let meta = con_meta(destino);
        if let Ok(mut archivo) = OpenOptions::new().write(true).create_new(true).open(&meta) {
            nuevos.push(meta);
            let guid = crate::eventos::uuid();
            write!(archivo, "fileFormatVersion: 2\nguid: {guid}\n")?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(&temporal);
    match hecho {
        Ok(()) => Ok(nuevos),
        Err(e) => {
            deshacer(&nuevos);
            Err(e)
        }
    }
}

fn con_meta(ruta: &Path) -> PathBuf {
    let mut meta = ruta.as_os_str().to_owned();
    meta.push(".meta");
    PathBuf::from(meta)
}

fn deshacer(nuevos: &[PathBuf]) {
    for n in nuevos {
        let _ = fs::remove_file(n);
    }
}

/// De los que Unity VC no conoce, los que hacen falta para enviar `ruta`: ella, su `.meta` y las carpetas
/// nuevas que la contienen con los suyos.
fn para_agregar(ruta: &str, nuevos: &[String]) -> Vec<String> {
    let ruta = ruta.to_lowercase();
    nuevos
        .iter()
        .filter(|n| {
            let base = n.strip_suffix(".meta").unwrap_or(n).to_lowercase();
            ruta == base || ruta.starts_with(&format!("{base}/"))
        })
        .cloned()
        .collect()
}

/// Rama y clases de la tarea si quien usa la app puede asignarle archivos: las mismas reglas de un envío.
fn autorizar(estado: &AppState, tarea_id: &str) -> Resultado<(String, &'static [Clase])> {
    let yo = estado.exigir_permiso("asignar_recurso")?;
    estado.con_db(|db| {
        let c = db.conexion();
        let tarea = crate::db::tareas::obtener(c, tarea_id.trim())?;
        let clases = Clase::de_tarea(tarea.tipo);
        if clases.is_empty() {
            return Err(Error::Validacion(
                "A las tareas de este tipo no se les asignan archivos".into(),
            ));
        }
        let rama = tarea.rama_asociada.ok_or_else(|| {
            Error::Validacion("Primero toma la tarea: el archivo se guarda en su rama".into())
        })?;
        crate::tareas::tarea_para_checkin(c, &yo.email, &rama)?;
        Ok((rama, clases))
    })
}

/// Guarda el archivo (o su recorte) en la carpeta elegida, dentro de la rama de la tarea, y lo deja listo
/// para enviar: **no** hace check-in. Si ya hay uno con ese nombre y no se pidió `reemplazar`, no toca nada.
pub fn asignar_en(estado: &AppState, datos: &DatosAsignacion) -> Resultado<Asignacion> {
    let (rama, clases) = autorizar(estado, &datos.tarea_id)?;
    let workspace = estado.workspace_abierto()?;
    let (real, revisado) = revisar_origen(&datos.origen, clases)?;
    if let Some(r) = datos.recorte {
        if let Some(motivo) = revisado.sin_recorte {
            return Err(Error::Validacion(motivo));
        }
        if !matches!(
            (r, revisado.clase),
            (Recorte::Imagen { .. }, Clase::Imagen) | (Recorte::Audio { .. }, Clase::Audio)
        ) {
            return Err(Error::Validacion("Ese archivo no se puede recortar".into()));
        }
    }
    let editado = match &datos.texto {
        None => None,
        Some(_) if revisado.clase != Clase::Script || datos.recorte.is_some() => {
            return Err(Error::Validacion(
                "Solo se edita el texto de un script".into(),
            ));
        }
        Some(texto) => Some(script_editado(&real, texto)?),
    };
    let ext = match datos.recorte {
        Some(Recorte::Audio { .. }) => "wav".to_string(),
        _ => extension(&revisado.nombre),
    };
    let nombre = datos.nombre.clone().unwrap_or_else(|| {
        if extension(&revisado.nombre) == ext {
            return revisado.nombre.clone();
        }
        let base = Path::new(&revisado.nombre).file_stem().unwrap_or_default();
        format!("{}.{ext}", base.to_string_lossy())
    });
    validar_nombre(&nombre)?;
    if extension(&nombre) != ext {
        return Err(Error::Validacion(format!(
            "El nombre tiene que terminar en .{ext}"
        )));
    }
    let _mutacion = estado
        .iniciar_cambio_workspace()
        .ok_or_else(|| Error::Validacion("Ya hay una operación de cambios en curso".into()))?;
    let _operacion = estado.iniciar_operacion();
    let actual = rama_actual_workspace(estado, &workspace)?.rama;
    if !actual.eq_ignore_ascii_case(rama.trim_end_matches('/')) {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto está en {actual}, no en la rama de esta tarea"
        )));
    }
    let assets = raiz(&workspace)?;
    let dir = dentro_de_assets(&workspace, &datos.carpeta)?;
    if !dir.is_dir() {
        return Err(Error::Validacion(format!(
            "{} no es una carpeta",
            datos.carpeta
        )));
    }
    let mut destino = dir.join(&nombre);
    let mut existe = false;
    if let Ok(meta) = fs::symlink_metadata(&destino) {
        if !meta.is_file() {
            return Err(Error::Validacion(format!(
                "En esa carpeta ya hay algo que no es un archivo y se llama \"{nombre}\""
            )));
        }
        existe = true;
        // Con las mayúsculas que ya tiene: en Windows son el mismo archivo.
        destino = fs::canonicalize(&destino)?;
    }
    let ruta = relativa(&assets, &destino);
    // Elegir un archivo que ya está ahí: solo falta que quede en el control de versiones.
    let el_mismo = existe && destino == real && datos.recorte.is_none() && editado.is_none();
    if existe && !el_mismo && !datos.reemplazar {
        return Ok(Asignacion::Existe {
            sugerido: nombre_libre(&dir, &nombre, revisado.clase),
            ruta,
        });
    }
    let nuevos = if el_mismo {
        Vec::new()
    } else {
        poner(&destino, existe, |salida| match (datos.recorte, &editado) {
            (Some(r), _) => escribir_recorte(&real, r, salida),
            (None, Some(bytes)) => Ok(salida.write_all(bytes)?),
            (None, None) => copiar_entero(&real, salida),
        })?
    };
    let listo = (|| -> Resultado<()> {
        let agregables = para_agregar(&ruta, &sin_agregar(estado, &workspace)?);
        // Uno recién creado que Unity VC no lista como nuevo está en su lista de ignorados.
        if !nuevos.is_empty() && !agregables.iter().any(|n| n.eq_ignore_ascii_case(&ruta)) {
            return Err(Error::Validacion(
                "Unity Version Control ignora los archivos de esa carpeta: elige otra".into(),
            ));
        }
        agregar(estado, &workspace, &agregables)
    })();
    if let Err(e) = listo {
        deshacer(&nuevos);
        return Err(e);
    }
    Ok(Asignacion::Guardado { ruta })
}

/// Archivos de los tipos de la tarea que cambió su rama: los que faltan por enviar y los ya enviados, si
/// siguen en la carpeta del proyecto y esta está en la rama.
pub fn de_tarea_en(estado: &AppState, tarea_id: &str) -> Resultado<Vec<ElementoAssets>> {
    estado.exigir_permiso("recursos_de_tarea")?;
    let (tarea, envios) = estado.con_db(|db| {
        let c = db.conexion();
        let tarea = crate::db::tareas::obtener(c, tarea_id.trim())?;
        let envios: Vec<i64> = crate::db::commits::de_tarea(c, &tarea.id)?
            .into_iter()
            .filter_map(|x| x.hash.parse().ok())
            .collect();
        Ok((tarea, envios))
    })?;
    let clases = Clase::de_tarea(tarea.tipo);
    let Some(rama) = tarea.rama_asociada.filter(|_| !clases.is_empty()) else {
        return Ok(Vec::new());
    };
    let workspace = estado.workspace_abierto()?;
    if !rama_actual_workspace(estado, &workspace)?
        .rama
        .eq_ignore_ascii_case(rama.trim_end_matches('/'))
    {
        return Ok(Vec::new());
    }
    let limpia = |r: &String| r.replace('\\', "/").trim_start_matches('/').to_string();
    let mut rutas: BTreeSet<String> = ramas::cambios_pendientes(estado, &workspace)?
        .iter()
        .map(limpia)
        .collect();
    if !envios.is_empty() {
        let repo = estado.repo_abierto()?;
        let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
        for cs in envios {
            let del_envio = ramas::archivos_changeset(estado, Some(&workspace), &repo_cm, cs)?;
            rutas.extend(del_envio.iter().map(limpia));
        }
    }
    Ok(elementos_de(&workspace, clases, rutas))
}

fn elementos_de(
    workspace: &Path,
    clases: &[Clase],
    rutas: impl IntoIterator<Item = String>,
) -> Vec<ElementoAssets> {
    let mut lista: Vec<ElementoAssets> = rutas
        .into_iter()
        .filter_map(|ruta| {
            let clase = exigir_formato(&ruta, clases).ok()?;
            let real = dentro_de_assets(workspace, &ruta).ok()?;
            let meta = fs::metadata(&real).ok()?;
            Some(ElementoAssets {
                nombre: real.file_name()?.to_string_lossy().into_owned(),
                ruta,
                es_carpeta: false,
                clase: Some(clase),
                tamano: meta.len(),
                modificado: milisegundos(&meta),
            })
        })
        .collect();
    ordenar(&mut lista);
    lista
}

// ---------- Lo que pide la pantalla ----------

pub fn revisar_en(
    estado: &AppState,
    archivos: &[String],
    clases: &[Clase],
) -> Resultado<Vec<ArchivoRevisado>> {
    estado.exigir_permiso("revisar_recursos")?;
    archivos
        .iter()
        .map(|a| revisar_origen(a, clases).map(|(_, r)| r))
        .collect()
}

pub fn listar_en(estado: &AppState, carpeta: &str) -> Resultado<ListaAssets> {
    estado.exigir_permiso("listar_assets")?;
    listar(&estado.workspace_abierto()?, carpeta)
}

pub fn buscar_en(estado: &AppState, texto: &str, clases: &[Clase]) -> Resultado<ListaAssets> {
    estado.exigir_permiso("buscar_assets")?;
    buscar(&estado.workspace_abierto()?, texto, clases)
}

pub fn miniatura_en(
    estado: &AppState,
    ruta: &str,
    lado: u32,
    del_equipo: bool,
) -> Resultado<Option<String>> {
    estado.exigir_permiso("miniatura_recurso")?;
    let real = archivo_visible(estado, ruta, del_equipo, &[Clase::Imagen])?;
    Ok(miniatura(&real, lado))
}

/// Ruta en el equipo de una imagen, un audio, un video o un modelo, para que la pantalla lo lea por partes.
pub fn ruta_para_ver_en(estado: &AppState, ruta: &str, del_equipo: bool) -> Resultado<String> {
    estado.exigir_permiso("ruta_para_ver")?;
    let vistas = [Clase::Imagen, Clase::Audio, Clase::Video, Clase::Modelo];
    let real = archivo_visible(estado, ruta, del_equipo, &vistas)?;
    Ok(sin_prefijo(&real))
}

pub fn leer_script_en(estado: &AppState, ruta: &str, del_equipo: bool) -> Resultado<TextoScript> {
    estado.exigir_permiso("leer_script")?;
    leer_script(&archivo_visible(
        estado,
        ruta,
        del_equipo,
        &[Clase::Script],
    )?)
}

pub fn clases_de_script_en(estado: &AppState, texto: &str) -> Resultado<Vec<String>> {
    estado.exigir_permiso("clases_de_script")?;
    Ok(clases_unity(texto))
}

/// Lo que nombra un modelo y se encontró cerca, con rutas como la suya (de `Assets` o del equipo).
pub fn partes_modelo_en(
    estado: &AppState,
    ruta: &str,
    del_equipo: bool,
) -> Resultado<Vec<ParteModelo>> {
    estado.exigir_permiso("partes_modelo")?;
    let real = archivo_visible(estado, ruta, del_equipo, &[Clase::Modelo])?;
    let assets = if del_equipo {
        None
    } else {
        Some(raiz(&estado.workspace_abierto()?)?)
    };
    partes_modelo(&real, assets.as_deref())
}

/// Forma de onda de un audio del equipo que se va a asignar.
pub fn onda_en(estado: &AppState, origen: &str) -> Resultado<Onda> {
    estado.exigir_permiso("onda_audio")?;
    recorte::onda(&archivo_visible(estado, origen, true, &[Clase::Audio])?)
}

#[cfg(test)]
#[path = "recursos_pruebas.rs"]
mod tests;
