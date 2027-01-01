//! Recorte de imágenes y audios antes de guardarlos en `Assets` (ver `recursos`). Solo se lee el archivo de
//! la persona: el resultado se escribe en otro.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::tiff::TiffEncoder;
use image::codecs::webp::WebPEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as ErrorAudio;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::{Error, Resultado};

const LADO_MAXIMO: u32 = 16_384;
/// Barras de la forma de onda que se dibuja.
const BARRAS: usize = 600;
const CUADROS_POR_BLOQUE: usize = 1024;
/// Menos que esto no es un pedazo de audio: es un toque sin querer.
const AUDIO_MINIMO: f64 = 0.02;

/// Lo que se conserva: en píxeles de la imagen original o en segundos del audio.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "tipo", rename_all = "lowercase")]
pub enum Recorte {
    Imagen {
        x: u32,
        y: u32,
        ancho: u32,
        alto: u32,
    },
    Audio {
        desde: f64,
        hasta: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Onda {
    pub duracion: f64,
    /// Volumen de cada tramo, de 0 a 1.
    pub picos: Vec<f32>,
}

fn no_se_pudo(e: impl std::fmt::Display) -> Error {
    Error::Archivos(format!("no se pudo leer el archivo ({e})"))
}

// ---------- Imágenes ----------

/// Formatos de imagen que BranchBoard sabe abrir.
pub fn formato_imagen(ext: &str) -> Option<ImageFormat> {
    Some(match ext {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "bmp" => ImageFormat::Bmp,
        "gif" => ImageFormat::Gif,
        "tga" => ImageFormat::Tga,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "webp" => ImageFormat::WebP,
        _ => return None,
    })
}

fn decodificador(ruta: &Path, formato: ImageFormat) -> Resultado<impl ImageDecoder> {
    let mut lector = ImageReader::with_format(BufReader::new(File::open(ruta)?), formato);
    let mut limites = Limits::default();
    limites.max_image_width = Some(LADO_MAXIMO);
    limites.max_image_height = Some(LADO_MAXIMO);
    lector.limits(limites);
    lector.into_decoder().map_err(no_se_pudo)
}

/// Ancho y alto tal como se ve (una foto de celular puede venir girada).
pub fn dimensiones(ruta: &Path, formato: ImageFormat) -> Resultado<(u32, u32)> {
    let mut d = decodificador(ruta, formato)?;
    let (ancho, alto) = d.dimensions();
    Ok(match d.orientation().map_err(no_se_pudo)? {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (alto, ancho),
        _ => (ancho, alto),
    })
}

/// La imagen derecha y su perfil de color.
pub fn abrir_imagen(
    ruta: &Path,
    formato: ImageFormat,
) -> Resultado<(DynamicImage, Option<Vec<u8>>)> {
    let mut d = decodificador(ruta, formato)?;
    let orientacion = d.orientation().map_err(no_se_pudo)?;
    let perfil = d.icc_profile().ok().flatten();
    let mut imagen = DynamicImage::from_decoder(d).map_err(no_se_pudo)?;
    imagen.apply_orientation(orientacion);
    Ok((imagen, perfil))
}

/// Escribe en `salida` el pedazo de la imagen, en su mismo formato, resolución y transparencia.
pub fn recortar_imagen(
    ruta: &Path,
    formato: ImageFormat,
    (x, y, ancho, alto): (u32, u32, u32, u32),
    salida: &mut File,
) -> Resultado<()> {
    let (imagen, perfil) = abrir_imagen(ruta, formato)?;
    let cabe = |desde: u32, largo: u32, total: u32| {
        largo > 0 && desde.checked_add(largo).is_some_and(|fin| fin <= total)
    };
    if !cabe(x, ancho, imagen.width()) || !cabe(y, alto, imagen.height()) {
        return Err(Error::Validacion("El recorte se sale de la imagen".into()));
    }
    let pedazo = imagen.crop_imm(x, y, ancho, alto);
    let mut salida = BufWriter::new(salida);
    macro_rules! con_perfil {
        ($codificador:expr) => {{
            let mut c = $codificador;
            if let Some(p) = perfil {
                let _ = c.set_icc_profile(p);
            }
            pedazo.write_with_encoder(c)
        }};
    }
    match formato {
        ImageFormat::Png => con_perfil!(PngEncoder::new(&mut salida)),
        ImageFormat::Jpeg => con_perfil!(JpegEncoder::new_with_quality(&mut salida, 95)),
        ImageFormat::WebP => con_perfil!(WebPEncoder::new_lossless(&mut salida)),
        ImageFormat::Tiff => con_perfil!(TiffEncoder::new(&mut salida)),
        otro => pedazo.write_to(&mut salida, otro),
    }
    .map_err(|e| Error::Archivos(format!("no se pudo guardar el recorte ({e})")))?;
    salida.flush()?;
    Ok(())
}

// ---------- Audio ----------

/// Pasa por el sonido de a poco, sin cargarlo entero: `(muestras intercaladas, canales, frecuencia)`.
fn recorrer_audio(
    ruta: &Path,
    mut cada: impl FnMut(&[f32], usize, u32) -> Resultado<bool>,
) -> Resultado<()> {
    let mut pista_ext = Hint::new();
    if let Some(ext) = ruta.extension() {
        pista_ext.with_extension(&ext.to_string_lossy());
    }
    let fuente = MediaSourceStream::new(Box::new(File::open(ruta)?), Default::default());
    let opciones = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let mut formato = symphonia::default::get_probe()
        .format(&pista_ext, fuente, &opciones, &MetadataOptions::default())
        .map_err(no_se_pudo)?
        .format;
    let pista = formato
        .default_track()
        .ok_or_else(|| no_se_pudo("no tiene sonido"))?;
    let id = pista.id;
    let mut decodificador = symphonia::default::get_codecs()
        .make(&pista.codec_params, &DecoderOptions::default())
        .map_err(no_se_pudo)?;
    loop {
        let paquete = match formato.next_packet() {
            Ok(p) => p,
            // Así avisa la librería que se acabó el archivo.
            Err(ErrorAudio::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(ErrorAudio::ResetRequired) => break,
            Err(e) => return Err(no_se_pudo(e)),
        };
        if paquete.track_id() != id {
            continue;
        }
        let sonido = match decodificador.decode(&paquete) {
            Ok(s) => s,
            // Un pedazo dañado se salta, como hacen los reproductores.
            Err(ErrorAudio::DecodeError(_)) => continue,
            Err(e) => return Err(no_se_pudo(e)),
        };
        if sonido.frames() == 0 {
            continue;
        }
        let forma = *sonido.spec();
        let mut muestras = SampleBuffer::<f32>::new(sonido.capacity() as u64, forma);
        muestras.copy_interleaved_ref(sonido);
        if !cada(muestras.samples(), forma.channels.count(), forma.rate)? {
            break;
        }
    }
    Ok(())
}

pub fn onda(ruta: &Path) -> Resultado<Onda> {
    let mut bloques: Vec<f32> = Vec::new();
    let (mut pico, mut en_bloque) = (0f32, 0usize);
    let (mut cuadros, mut frecuencia) = (0u64, 0u32);
    recorrer_audio(ruta, |muestras, canales, f| {
        frecuencia = f;
        for cuadro in muestras.chunks(canales) {
            pico = cuadro.iter().fold(pico, |p, m| p.max(m.abs()));
            en_bloque += 1;
            cuadros += 1;
            if en_bloque == CUADROS_POR_BLOQUE {
                bloques.push(pico.min(1.0));
                (pico, en_bloque) = (0.0, 0);
            }
        }
        Ok(true)
    })?;
    if en_bloque > 0 {
        bloques.push(pico.min(1.0));
    }
    if cuadros == 0 || frecuencia == 0 {
        return Err(no_se_pudo("no tiene sonido"));
    }
    let n = bloques.len().min(BARRAS);
    let picos = (0..n)
        .map(|i| {
            bloques[i * bloques.len() / n..(i + 1) * bloques.len() / n]
                .iter()
                .fold(0f32, |a, b| a.max(*b))
        })
        .collect();
    Ok(Onda {
        duracion: cuadros as f64 / frecuencia as f64,
        picos,
    })
}

/// Escribe en `salida` un `.wav` con el pedazo elegido. De un `.wav` se copian las muestras tal cual; lo
/// comprimido (mp3, ogg) se guarda en 16 bits: volver a comprimirlo pediría un codificador aparte.
pub fn recortar_audio(ruta: &Path, desde: f64, hasta: f64, salida: &mut File) -> Resultado<()> {
    if !desde.is_finite() || !hasta.is_finite() || desde < 0.0 || hasta - desde < AUDIO_MINIMO {
        return Err(Error::Validacion(
            "Elige un pedazo más largo del audio".into(),
        ));
    }
    if recortar_wav(ruta, desde, hasta, salida)? {
        return Ok(());
    }
    let mut escritor = BufWriter::new(&mut *salida);
    escritor.write_all(&[0; 44])?;
    let (mut cuadro, mut datos) = (0u64, 0u64);
    let (mut canales, mut frecuencia) = (0usize, 0u32);
    recorrer_audio(ruta, |muestras, c, f| {
        (canales, frecuencia) = (c, f);
        let inicio = (desde * f as f64).round() as u64;
        let fin = (hasta * f as f64).round() as u64;
        for m in muestras.chunks(c) {
            if cuadro >= inicio && cuadro < fin {
                for v in m {
                    let entero = (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    escritor.write_all(&entero.to_le_bytes())?;
                }
                datos += 2 * c as u64;
            }
            cuadro += 1;
        }
        Ok(cuadro < fin)
    })?;
    escritor.flush()?;
    drop(escritor);
    if datos == 0 {
        return Err(Error::Validacion(
            "El recorte queda después del final del audio".into(),
        ));
    }
    let mut fmt = Vec::new();
    fmt.extend(1u16.to_le_bytes());
    fmt.extend((canales as u16).to_le_bytes());
    fmt.extend(frecuencia.to_le_bytes());
    fmt.extend((frecuencia * canales as u32 * 2).to_le_bytes());
    fmt.extend((canales as u16 * 2).to_le_bytes());
    fmt.extend(16u16.to_le_bytes());
    let cabecera = cabecera_wav(&fmt, datos)?;
    salida.seek(SeekFrom::Start(0))?;
    salida.write_all(&cabecera)?;
    Ok(())
}

fn cabecera_wav(fmt: &[u8], datos: u64) -> Resultado<Vec<u8>> {
    // El tamaño de RIFF cuenta el relleno del final; el de los datos, no.
    let total = u32::try_from(datos + datos % 2 + 20 + fmt.len() as u64)
        .map_err(|_| Error::Validacion("El pedazo es demasiado largo para un .wav".into()))?;
    let mut b = b"RIFF".to_vec();
    b.extend(total.to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend((fmt.len() as u32).to_le_bytes());
    b.extend(fmt);
    b.extend(b"data");
    b.extend((datos as u32).to_le_bytes());
    Ok(b)
}

/// `false` si no es un `.wav` sin comprimir (entonces hay que decodificarlo).
fn recortar_wav(ruta: &Path, desde: f64, hasta: f64, salida: &mut File) -> Resultado<bool> {
    let mut f = File::open(ruta)?;
    let largo = f.metadata()?.len();
    let mut inicio = [0u8; 12];
    if f.read_exact(&mut inicio).is_err() || &inicio[..4] != b"RIFF" || &inicio[8..] != b"WAVE" {
        return Ok(false);
    }
    let mut fmt: Vec<u8> = Vec::new();
    let tamano = loop {
        let mut cabeza = [0u8; 8];
        if f.read_exact(&mut cabeza).is_err() {
            return Ok(false);
        }
        let tamano = u32::from_le_bytes([cabeza[4], cabeza[5], cabeza[6], cabeza[7]]) as u64;
        match &cabeza[..4] {
            b"data" => break tamano,
            b"fmt " if (16..=1024).contains(&tamano) && tamano % 2 == 0 => {
                fmt = vec![0; tamano as usize];
                f.read_exact(&mut fmt)?;
            }
            _ => {
                f.seek(SeekFrom::Current((tamano + tamano % 2) as i64))?;
            }
        }
    };
    let u16_en = |i: usize| fmt.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    // PCM, decimales o "extendido": un cuadro ocupa siempre lo mismo.
    if !matches!(u16_en(0), Some(1 | 3 | 0xFFFE)) {
        return Ok(false);
    }
    let frecuencia = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]) as f64;
    let cuadro = u16_en(12).unwrap_or(0) as u64;
    if cuadro == 0 || frecuencia == 0.0 {
        return Ok(false);
    }
    let comienzo = f.stream_position()?;
    let cuadros = tamano.min(largo.saturating_sub(comienzo)) / cuadro;
    let a = ((desde * frecuencia).round() as u64).min(cuadros);
    let b = ((hasta * frecuencia).round() as u64).min(cuadros);
    let datos = (b - a) * cuadro;
    if datos == 0 {
        return Err(Error::Validacion(
            "El recorte queda después del final del audio".into(),
        ));
    }
    salida.write_all(&cabecera_wav(&fmt, datos)?)?;
    f.seek(SeekFrom::Start(comienzo + a * cuadro))?;
    std::io::copy(&mut f.take(datos), salida)?;
    if datos % 2 == 1 {
        salida.write_all(&[0])?;
    }
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;

    /// PNG con transparencia: cada píxel dice dónde está.
    pub(crate) fn png(ancho: u32, alto: u32) -> Vec<u8> {
        let mut b = Vec::new();
        DynamicImage::ImageRgba8(image::RgbaImage::from_fn(ancho, alto, |x, y| {
            image::Rgba([x as u8, y as u8, 7, if x % 2 == 0 { 0 } else { 128 }])
        }))
        .write_to(&mut Cursor::new(&mut b), ImageFormat::Png)
        .unwrap();
        b
    }

    /// Un segundo a 8000 Hz: medio en silencio y medio sonando.
    pub(crate) fn wav() -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend(b"\x01\0\x01\0");
        fmt.extend(8000u32.to_le_bytes());
        fmt.extend(16000u32.to_le_bytes());
        fmt.extend(b"\x02\0\x10\0");
        let mut b = cabecera_wav(&fmt, 16000).unwrap();
        for i in 0..8000i32 {
            let v = if i < 4000 { 0 } else { (i % 100) as i16 * 200 };
            b.extend(v.to_le_bytes());
        }
        b
    }

    fn recorta(entrada: &[u8], ext: &str, r: Recorte) -> Resultado<Vec<u8>> {
        let d = tempfile::tempdir().unwrap();
        let origen = d.path().join(format!("origen.{ext}"));
        fs::write(&origen, entrada).unwrap();
        let destino = d.path().join("destino");
        let mut salida = File::create(&destino).unwrap();
        match r {
            Recorte::Imagen { x, y, ancho, alto } => recortar_imagen(
                &origen,
                formato_imagen(ext).unwrap(),
                (x, y, ancho, alto),
                &mut salida,
            )?,
            Recorte::Audio { desde, hasta } => recortar_audio(&origen, desde, hasta, &mut salida)?,
        }
        assert_eq!(fs::read(&origen).unwrap(), entrada, "el original no cambia");
        Ok(fs::read(destino).unwrap())
    }

    #[test]
    fn recorta_la_imagen_sin_perder_resolucion_ni_transparencia() {
        let r = Recorte::Imagen {
            x: 10,
            y: 20,
            ancho: 30,
            alto: 15,
        };
        for ext in ["png", "webp", "tiff", "tga", "bmp"] {
            let formato = formato_imagen(ext).unwrap();
            let mut entrada = Vec::new();
            image::load_from_memory(&png(64, 48))
                .unwrap()
                .write_to(&mut Cursor::new(&mut entrada), formato)
                .unwrap();
            let salida = recorta(&entrada, ext, r).unwrap();
            let img = image::load_from_memory_with_format(&salida, formato).unwrap();
            assert_eq!((img.width(), img.height()), (30, 15), "{ext}");
            let p = img.to_rgba8();
            assert_eq!(p.get_pixel(0, 0).0, [10, 20, 7, 0], "{ext}");
            assert_eq!(p.get_pixel(29, 14).0, [39, 34, 7, 128], "{ext}");
        }
        let foto = image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30]));
        let mut jpg = Vec::new();
        foto.write_to(&mut Cursor::new(&mut jpg), ImageFormat::Jpeg)
            .unwrap();
        let salida = recorta(&jpg, "jpg", r).unwrap();
        let img = image::load_from_memory_with_format(&salida, ImageFormat::Jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (30, 15));
    }

    #[test]
    fn un_recorte_que_se_sale_no_se_guarda() {
        for (x, y, ancho, alto) in [
            (0, 0, 65, 10),
            (60, 0, 5, 5),
            (0, 0, 0, 5),
            (u32::MAX, 0, 2, 2),
        ] {
            let r = Recorte::Imagen { x, y, ancho, alto };
            assert!(recorta(&png(64, 48), "png", r).is_err());
        }
        for (desde, hasta) in [(0.5, 0.5), (-1.0, 1.0), (5.0, 6.0), (f64::NAN, 1.0)] {
            assert!(recorta(&wav(), "wav", Recorte::Audio { desde, hasta }).is_err());
        }
    }

    #[test]
    fn recorta_el_wav_copiando_sus_muestras() {
        let r = Recorte::Audio {
            desde: 0.25,
            hasta: 0.75,
        };
        let entrada = wav();
        let salida = recorta(&entrada, "wav", r).unwrap();
        assert_eq!(
            salida.len(),
            44 + 8000,
            "medio segundo a 8000 Hz de 16 bits"
        );
        assert_eq!(salida[44..], entrada[44 + 4000..44 + 12000]);
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("r.wav");
        fs::write(&f, salida).unwrap();
        let o = onda(&f).unwrap();
        assert!((o.duracion - 0.5).abs() < 0.001);
        assert!(o.picos[0] < 0.01 && *o.picos.last().unwrap() > 0.5);
    }

    /// Con archivos comprimidos de verdad: hace falta `ffmpeg`, que no está en todos los equipos.
    #[test]
    #[ignore = "usa ffmpeg para crear los archivos comprimidos"]
    fn recorta_mp3_y_ogg_a_wav() {
        let d = tempfile::tempdir().unwrap();
        for ext in ["mp3", "ogg"] {
            let f = d.path().join(format!("tono.{ext}"));
            let hecho = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i"])
                .arg("sine=frequency=440:duration=3:sample_rate=44100")
                .args(["-ac", "2"])
                .arg(&f)
                .status()
                .unwrap();
            assert!(hecho.success());
            let o = onda(&f).unwrap();
            assert!((o.duracion - 3.0).abs() < 0.06, "{ext}: {}", o.duracion);
            let r = Recorte::Audio {
                desde: 1.0,
                hasta: 2.5,
            };
            let salida = recorta(&fs::read(&f).unwrap(), ext, r).unwrap();
            assert_eq!(salida.len(), 44 + 66150 * 4, "{ext}: 1,5 s en estéreo");
        }
    }
}
