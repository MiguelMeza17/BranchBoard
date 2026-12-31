//! Lógica de dominio y sincronización por `ops/` para el chat del equipo (#119).
//!
//! - Los [`TIPOS`] publican eventos para replicarse entre máquinas (quien envía queda contado como
//!   lector inicial).
//! - `marcar_chat_leido`, `eliminar_chat` y `silenciar_chat` son locales por usuario en SQLite.
//! - Fijar, reaccionar y entrar o salir de un grupo llevan su `fecha` en el payload: gana la más
//!   nueva, así un evento repetido o que llega tarde no deshace nada (#336).
//! - Quien entra a un grupo ve los mensajes anteriores, ya leídos (se filtra por ser miembro hoy).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::chat::{self as db_chat, Fijado, GrupoChat, Mensaje, Reaccion, GRUPO_GENERAL};
use crate::db::configuracion::{self, CLAVE_NOMBRE_PROYECTO};
use crate::db::usuarios;
use crate::error::{Error, Resultado};
use crate::eventos::{self, Evento};
use crate::modelo::normalizar_email;
use crate::tareas::rol_de;

/// Tipos de evento de chat manejados desde `ops/`.
pub const TIPOS: &[&str] = &[
    "enviar_chat",
    "crear_grupo_chat",
    "fijar_mensaje_chat",
    "reaccionar_chat",
    "salir_grupo_chat",
    "agregar_a_grupo_chat",
];

/// Las reacciones disponibles (las mismas de `EMOJIS_CHAT` en el frontend).
pub const EMOJIS: &[&str] = &["👍", "❤️", "😂", "🎉", "👀", "✅"];

/// Máximo de caracteres de un mensaje (igual que en la pantalla).
pub const MAX_MENSAJE: usize = 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CambioFijado {
    mensaje_id: String,
    fijado: bool,
    fecha: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CambioReaccion {
    mensaje_id: String,
    emoji: String,
    activa: bool,
    fecha: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SalidaGrupo {
    grupo_id: String,
    fecha: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EntradaGrupo {
    grupo_id: String,
    miembros: Vec<String>,
    fecha: String,
}

/// Un mensaje nuevo para los avisos de Windows (#336).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AvisoChat {
    /// Fila local del mensaje: orden de llegada a esta PC.
    pub fila: i64,
    pub mensaje_id: String,
    /// Lo que va en la ruta `/chat/:id`.
    pub conversacion: String,
    pub titulo_conversacion: String,
    pub de: String,
    pub texto: String,
    pub fecha: String,
    pub me_mencionan: bool,
}

/// Estado completo de chat visible para un usuario (#119).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EstadoChat {
    pub grupos: Vec<GrupoChat>,
    pub mensajes: Vec<Mensaje>,
    pub conversaciones_sin_leer: Vec<String>,
    pub eliminados: BTreeMap<String, String>,
    /// Conversaciones en silencio: `{ conversación -> hasta }`; `None` = siempre.
    pub silenciados: BTreeMap<String, Option<String>>,
    pub fijados: Vec<Fijado>,
    pub reacciones: Vec<Reaccion>,
}

fn normalizar_conversacion(conversacion: &str) -> Resultado<String> {
    let limpia = conversacion.trim();
    if limpia.is_empty() {
        return Err(Error::Validacion("Indica la conversación".into()));
    }
    if limpia.eq_ignore_ascii_case(GRUPO_GENERAL) {
        return Ok(GRUPO_GENERAL.to_string());
    }
    if limpia.contains('@') {
        return Ok(normalizar_email(limpia));
    }
    Ok(limpia.to_string())
}

fn exigir_acceso_conversacion(
    c: &Connection,
    yo: &str,
    conv: &str,
    para_enviar: bool,
) -> Resultado<()> {
    if conv == GRUPO_GENERAL {
        return Ok(());
    }
    if conv.contains('@') {
        if conv == yo {
            return Err(Error::Validacion(
                "No puedes abrir una conversación privada contigo mismo".into(),
            ));
        }
        if para_enviar && usuarios::buscar(c, conv)?.is_none() {
            return Err(Error::NoEncontrado(format!("el usuario {conv}")));
        }
        return Ok(());
    }
    let grupo = db_chat::buscar_grupo(c, conv)?
        .ok_or_else(|| Error::NoEncontrado(format!("el grupo de chat {conv}")))?;
    if !grupo.miembros.iter().any(|m| m == yo) {
        return Err(Error::SinPermiso);
    }
    Ok(())
}

/// Si `quien` participa en la conversación de `de` con `destino`.
fn participa(c: &Connection, quien: &str, de: &str, destino: &str) -> Resultado<bool> {
    if destino == GRUPO_GENERAL {
        return Ok(usuarios::buscar(c, quien)?.is_some());
    }
    if destino.contains('@') {
        return Ok(quien == de || quien == destino);
    }
    Ok(db_chat::buscar_grupo(c, destino)?.is_some_and(|g| g.miembros.iter().any(|m| m == quien)))
}

/// El mensaje `id`, si `yo` está hoy en su conversación.
fn mensaje_accesible(c: &Connection, yo: &str, id: &str) -> Resultado<Mensaje> {
    let m =
        db_chat::buscar_mensaje(c, id)?.ok_or_else(|| Error::NoEncontrado("ese mensaje".into()))?;
    if !participa(c, yo, &m.de, &m.para)? {
        return Err(Error::SinPermiso);
    }
    Ok(m)
}

fn a_iso(momento: DateTime<Utc>) -> String {
    momento.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn leer_fecha(fecha: &str) -> Resultado<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(fecha)
        .map(|f| f.with_timezone(&Utc))
        .map_err(|_| Error::Validacion(format!("Fecha no válida: {fecha}")))
}

/// `ahora`, o un milisegundo después de `previa` si el reloj de otra PC iba adelantado.
fn fecha_posterior(ahora: &str, previa: Option<String>) -> Resultado<String> {
    let ahora = leer_fecha(ahora)?;
    let minima = match previa {
        Some(p) => leer_fecha(&p)? + Duration::milliseconds(1),
        None => ahora,
    };
    Ok(a_iso(ahora.max(minima)))
}

fn publicar_como<T: Serialize>(
    c: &Connection,
    tipo: &str,
    autor: &str,
    ahora: &str,
    datos: &T,
    aplicar: impl FnOnce(&Connection) -> Resultado<()>,
) -> Resultado<()> {
    let payload = serde_json::to_value(datos)
        .map_err(|e| Error::Interno(format!("no se pudo serializar {tipo}: {e}")))?;
    let mut ev = Evento::nuevo(tipo, None, autor, payload);
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, aplicar)?;
    Ok(())
}

/// [`enviar_con`] sin menciones ni respuesta.
pub fn enviar(
    c: &Connection,
    emisor: &str,
    para: &str,
    texto: &str,
    ahora: &str,
) -> Resultado<Mensaje> {
    enviar_con(c, emisor, para, texto, &[], None, ahora)
}

/// Envía un mensaje al grupo general (`"grupo"`), a un grupo creado o en privado a un
/// compañero, y lo publica como evento (#119). Quien envía ya lo cuenta como leído.
/// `menciones` son correos de la conversación y `responde_a` un mensaje de ella (#336).
pub fn enviar_con(
    c: &Connection,
    emisor: &str,
    para: &str,
    texto: &str,
    menciones: &[String],
    responde_a: Option<&str>,
    ahora: &str,
) -> Resultado<Mensaje> {
    let de = normalizar_email(emisor);
    if usuarios::buscar(c, &de)?.is_none() {
        return Err(Error::NoEncontrado(format!("el usuario {de}")));
    }
    let destino = normalizar_conversacion(para)?;
    exigir_acceso_conversacion(c, &de, &destino, true)?;

    let texto_limpio = texto.trim();
    if texto_limpio.is_empty() {
        return Err(Error::Validacion(
            "Escribe un mensaje antes de enviarlo".into(),
        ));
    }
    if texto_limpio.chars().count() > MAX_MENSAJE {
        return Err(Error::Validacion(format!(
            "El mensaje es muy largo: máximo {MAX_MENSAJE} caracteres"
        )));
    }
    let mut mencionados = BTreeSet::new();
    for raw in menciones {
        let email = normalizar_email(raw);
        if !participa(c, &email, &de, &destino)? {
            return Err(Error::Validacion(
                "Solo puedes mencionar a quienes están en la conversación".into(),
            ));
        }
        mencionados.insert(email);
    }

    let msg = Mensaje {
        id: format!("M-{}", eventos::uuid()),
        de: de.clone(),
        para: destino,
        texto: texto_limpio.to_string(),
        fecha: ahora.to_string(),
        leido_por: vec![de.clone()],
        menciones: mencionados.into_iter().collect(),
        responde_a: responde_a.map(String::from),
    };
    if let Some(id) = responde_a {
        if !db_chat::buscar_mensaje(c, id)?.is_some_and(|o| o.misma_conversacion(&msg)) {
            return Err(Error::Validacion(
                "Solo puedes responder a un mensaje de esta conversación".into(),
            ));
        }
    }
    let mut ev = Evento::nuevo(
        "enviar_chat",
        None,
        &de,
        serde_json::to_value(&msg)
            .map_err(|e| Error::Interno(format!("no se pudo serializar enviar_chat: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_enviar_chat(tx, &de, &msg))?;
    Ok(msg)
}

/// Crea un grupo de chat (cualquier rol, siempre incluyendo al creador) y lo replica por `ops/` (#119).
pub fn crear_grupo(
    c: &Connection,
    creador: &str,
    nombre: &str,
    miembros: &[String],
    ahora: &str,
) -> Resultado<GrupoChat> {
    let creador_norm = normalizar_email(creador);
    if usuarios::buscar(c, &creador_norm)?.is_none() {
        return Err(Error::NoEncontrado(format!("el usuario {creador_norm}")));
    }
    let nombre_limpio = nombre.trim();
    if nombre_limpio.is_empty() {
        return Err(Error::Validacion("El grupo necesita un nombre".into()));
    }

    let mut unicos = BTreeSet::new();
    unicos.insert(creador_norm.clone());
    for raw in miembros {
        let email = normalizar_email(raw);
        if email.is_empty() {
            continue;
        }
        if usuarios::buscar(c, &email)?.is_none() {
            return Err(Error::NoEncontrado(format!("el usuario {email}")));
        }
        unicos.insert(email);
    }

    let grupo = GrupoChat {
        id: format!("GR-{}", eventos::uuid()),
        nombre: nombre_limpio.to_string(),
        miembros: unicos.into_iter().collect(),
        creado_por: creador_norm.clone(),
        fecha: ahora.to_string(),
    };
    let mut ev = Evento::nuevo(
        "crear_grupo_chat",
        None,
        &creador_norm,
        serde_json::to_value(&grupo)
            .map_err(|e| Error::Interno(format!("no se pudo serializar crear_grupo_chat: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_crear_grupo_chat(tx, &creador_norm, &grupo)
    })?;
    Ok(grupo)
}

fn aplicar_enviar_chat(c: &Connection, emisor: &str, raw: &Mensaje) -> Resultado<()> {
    let de = normalizar_email(&raw.de);
    if de != normalizar_email(emisor) {
        return Err(Error::SinPermiso);
    }
    if db_chat::buscar_mensaje(c, &raw.id)?.is_some() {
        return Ok(());
    }
    let destino = normalizar_conversacion(&raw.para)?;
    exigir_acceso_conversacion(c, &de, &destino, false)?;

    // Una mención o cita que ya no vale (p. ej. esa persona salió del grupo) se quita; el mensaje llega igual.
    let mut menciones = BTreeSet::new();
    for m in &raw.menciones {
        let email = normalizar_email(m);
        if participa(c, &email, &de, &destino)? {
            menciones.insert(email);
        }
    }
    let mut msg = Mensaje {
        id: raw.id.clone(),
        de: de.clone(),
        para: destino,
        texto: raw.texto.trim().to_string(),
        fecha: raw.fecha.clone(),
        leido_por: vec![de],
        menciones: menciones.into_iter().collect(),
        responde_a: None,
    };
    if let Some(id) = &raw.responde_a {
        if db_chat::buscar_mensaje(c, id)?.is_some_and(|o| o.misma_conversacion(&msg)) {
            msg.responde_a = Some(id.clone());
        }
    }
    db_chat::guardar_mensaje(c, &msg)
}

/// Fija o quita un mensaje para toda la conversación (#336).
pub fn fijar(c: &Connection, yo: &str, id: &str, fijado: bool, ahora: &str) -> Resultado<()> {
    let yo = normalizar_email(yo);
    mensaje_accesible(c, &yo, id)?;
    let cambio = CambioFijado {
        mensaje_id: id.to_string(),
        fijado,
        fecha: fecha_posterior(ahora, db_chat::fecha_fijado(c, id)?)?,
    };
    publicar_como(c, "fijar_mensaje_chat", &yo, ahora, &cambio, |tx| {
        aplicar_fijar(tx, &yo, &cambio)
    })
}

fn aplicar_fijar(c: &Connection, autor: &str, d: &CambioFijado) -> Resultado<()> {
    mensaje_accesible(c, autor, &d.mensaje_id)?;
    let fecha = a_iso(leer_fecha(&d.fecha)?);
    db_chat::fijar(c, &d.mensaje_id, d.fijado, autor, &fecha)
}

/// Pone o quita una reacción de `yo` en un mensaje (#336).
pub fn reaccionar(
    c: &Connection,
    yo: &str,
    id: &str,
    emoji: &str,
    activa: bool,
    ahora: &str,
) -> Resultado<()> {
    let yo = normalizar_email(yo);
    let cambio = CambioReaccion {
        mensaje_id: id.to_string(),
        emoji: emoji.to_string(),
        activa,
        fecha: fecha_posterior(ahora, db_chat::fecha_reaccion(c, id, &yo, emoji)?)?,
    };
    publicar_como(c, "reaccionar_chat", &yo, ahora, &cambio, |tx| {
        aplicar_reaccionar(tx, &yo, &cambio)
    })
}

fn aplicar_reaccionar(c: &Connection, autor: &str, d: &CambioReaccion) -> Resultado<()> {
    if !EMOJIS.contains(&d.emoji.as_str()) {
        return Err(Error::Validacion("Esa reacción no está disponible".into()));
    }
    mensaje_accesible(c, autor, &d.mensaje_id)?;
    let fecha = a_iso(leer_fecha(&d.fecha)?);
    db_chat::reaccionar(c, &d.mensaje_id, autor, &d.emoji, d.activa, &fecha)
}

fn grupo_de_miembro(c: &Connection, yo: &str, id: &str) -> Resultado<GrupoChat> {
    let grupo = db_chat::buscar_grupo(c, id)?
        .ok_or_else(|| Error::NoEncontrado(format!("el grupo de chat {id}")))?;
    if !grupo.miembros.iter().any(|m| m == yo) {
        return Err(Error::SinPermiso);
    }
    Ok(grupo)
}

/// Saca a `yo` de un grupo creado por el equipo (del general no se puede salir, #336).
pub fn salir_de_grupo(c: &Connection, yo: &str, grupo: &str, ahora: &str) -> Resultado<()> {
    let yo = normalizar_email(yo);
    if normalizar_conversacion(grupo)? == GRUPO_GENERAL {
        return Err(Error::Validacion(
            "No se puede salir del grupo del proyecto".into(),
        ));
    }
    grupo_de_miembro(c, &yo, grupo)?;
    let salida = SalidaGrupo {
        grupo_id: grupo.to_string(),
        fecha: fecha_posterior(ahora, db_chat::fecha_membresia(c, grupo, &yo)?)?,
    };
    publicar_como(c, "salir_grupo_chat", &yo, ahora, &salida, |tx| {
        aplicar_salir(tx, &yo, &salida)
    })
}

fn aplicar_salir(c: &Connection, autor: &str, d: &SalidaGrupo) -> Resultado<()> {
    let fecha = a_iso(leer_fecha(&d.fecha)?);
    let grupo = db_chat::buscar_grupo(c, &d.grupo_id)?
        .ok_or_else(|| Error::NoEncontrado(format!("el grupo de chat {}", d.grupo_id)))?;
    // Repetido: ya no está.
    if grupo.miembros.iter().any(|m| m == autor) {
        db_chat::cambiar_membresia(c, &grupo, autor, false, &fecha)?;
    }
    Ok(())
}

/// Agrega personas a un grupo; puede hacerlo cualquiera de sus miembros (#336).
pub fn agregar_a_grupo(
    c: &Connection,
    yo: &str,
    grupo: &str,
    personas: &[String],
    ahora: &str,
) -> Resultado<GrupoChat> {
    let yo = normalizar_email(yo);
    let actual = grupo_de_miembro(c, &yo, grupo)?;
    let mut nuevos = BTreeSet::new();
    let mut previa: Option<String> = None;
    for raw in personas {
        let email = normalizar_email(raw);
        if usuarios::buscar(c, &email)?.is_none() {
            return Err(Error::NoEncontrado(format!("el usuario {email}")));
        }
        if !actual.miembros.contains(&email) {
            previa = previa.max(db_chat::fecha_membresia(c, grupo, &email)?);
            nuevos.insert(email);
        }
    }
    if nuevos.is_empty() {
        return Err(Error::Validacion(
            "Elige a alguien que todavía no esté en el grupo".into(),
        ));
    }
    let entrada = EntradaGrupo {
        grupo_id: grupo.to_string(),
        miembros: nuevos.into_iter().collect(),
        fecha: fecha_posterior(ahora, previa)?,
    };
    publicar_como(c, "agregar_a_grupo_chat", &yo, ahora, &entrada, |tx| {
        aplicar_agregar(tx, &yo, &entrada)
    })?;
    grupo_de_miembro(c, &yo, grupo)
}

fn aplicar_agregar(c: &Connection, autor: &str, d: &EntradaGrupo) -> Resultado<()> {
    let fecha = a_iso(leer_fecha(&d.fecha)?);
    grupo_de_miembro(c, autor, &d.grupo_id)?;
    for raw in &d.miembros {
        let email = normalizar_email(raw);
        if !email.contains('@') {
            continue;
        }
        // Se vuelve a leer: cada entrada cambia la lista de miembros.
        let grupo = grupo_de_miembro(c, autor, &d.grupo_id)?;
        if db_chat::cambiar_membresia(c, &grupo, &email, true, &fecha)? {
            db_chat::leer_historial(c, &email, &d.grupo_id, &fecha)?;
        }
    }
    Ok(())
}

fn aplicar_crear_grupo_chat(c: &Connection, creador: &str, raw: &GrupoChat) -> Resultado<()> {
    let creador_norm = normalizar_email(&raw.creado_por);
    if creador_norm != normalizar_email(creador) {
        return Err(Error::SinPermiso);
    }
    if db_chat::buscar_grupo(c, &raw.id)?.is_some() {
        return Ok(());
    }
    let mut miembros: BTreeSet<String> = raw.miembros.iter().map(|m| normalizar_email(m)).collect();
    miembros.insert(creador_norm.clone());

    let grupo = GrupoChat {
        id: raw.id.clone(),
        nombre: raw.nombre.trim().to_string(),
        miembros: miembros.into_iter().filter(|m| !m.is_empty()).collect(),
        creado_por: creador_norm,
        fecha: raw.fecha.clone(),
    };
    db_chat::crear_grupo(c, &grupo)
}

fn leer_payload<T: serde::de::DeserializeOwned>(evento: &Evento) -> Resultado<T> {
    serde_json::from_value(evento.payload.clone())
        .map_err(|e| Error::Validacion(format!("{} inválido: {e}", evento.tipo)))
}

/// Reproduce un evento de chat recibido de otra PC exigiendo un emisor verificado.
pub fn aplicar_evento(c: &Connection, evento: &Evento) -> Resultado<()> {
    if rol_de(c, &evento.usuario)?.is_none() {
        return Err(Error::SinPermiso);
    }
    match evento.tipo.as_str() {
        "enviar_chat" => aplicar_enviar_chat(c, &evento.usuario, &leer_payload(evento)?),
        "crear_grupo_chat" => aplicar_crear_grupo_chat(c, &evento.usuario, &leer_payload(evento)?),
        "fijar_mensaje_chat" => aplicar_fijar(c, &evento.usuario, &leer_payload(evento)?),
        "reaccionar_chat" => aplicar_reaccionar(c, &evento.usuario, &leer_payload(evento)?),
        "salir_grupo_chat" => aplicar_salir(c, &evento.usuario, &leer_payload(evento)?),
        "agregar_a_grupo_chat" => aplicar_agregar(c, &evento.usuario, &leer_payload(evento)?),
        otro => Err(Error::Validacion(format!(
            "tipo de evento de chat no soportado: {otro}"
        ))),
    }
}

/// Estado completo del chat visible para `yo` en esta máquina (#119).
pub fn obtener_estado(c: &Connection, yo: &str, ahora: &str) -> Resultado<EstadoChat> {
    let yo_norm = normalizar_email(yo);
    let grupos = db_chat::grupos_de(c, &yo_norm)?;
    let mensajes = db_chat::listar_visibles(c, &yo_norm, &grupos)?;
    let conversaciones_sin_leer = db_chat::conversaciones_sin_leer(c, &yo_norm)?;
    let eliminados = db_chat::eliminados_de(c, &yo_norm)?;
    let silenciados = db_chat::silenciados_de(c, &yo_norm, ahora)?;
    let visibles: BTreeSet<&str> = mensajes.iter().map(|m| m.id.as_str()).collect();
    let mut fijados = db_chat::fijados(c)?;
    fijados.retain(|f| visibles.contains(f.mensaje_id.as_str()));
    let mut reacciones = db_chat::reacciones(c)?;
    reacciones.retain(|r| visibles.contains(r.mensaje_id.as_str()));
    Ok(EstadoChat {
        grupos,
        mensajes,
        conversaciones_sin_leer,
        eliminados,
        silenciados,
        fijados,
        reacciones,
    })
}

/// Silencia una conversación para `yo` en esta PC: 1 u 8 horas, o siempre con `None` (#336).
pub fn silenciar(
    c: &Connection,
    yo: &str,
    conversacion: &str,
    horas: Option<u32>,
    ahora: &str,
) -> Resultado<()> {
    let yo = normalizar_email(yo);
    let conv = normalizar_conversacion(conversacion)?;
    exigir_acceso_conversacion(c, &yo, &conv, false)?;
    let hasta = match horas {
        None => None,
        Some(h @ (1 | 8)) => Some(a_iso(leer_fecha(ahora)? + Duration::hours(h.into()))),
        Some(_) => {
            return Err(Error::Validacion(
                "Elige silenciar 1 hora, 8 horas o siempre".into(),
            ))
        }
    };
    db_chat::silenciar(c, &yo, &conv, hasta.as_deref())
}

/// Vuelve a avisar de una conversación silenciada (local, #336).
pub fn quitar_silencio(c: &Connection, yo: &str, conversacion: &str) -> Resultado<()> {
    db_chat::quitar_silencio(
        c,
        &normalizar_email(yo),
        &normalizar_conversacion(conversacion)?,
    )
}

/// Fila del último mensaje guardado en esta PC (0 si no hay): desde ahí avisa [`mensajes_para_avisar`].
pub fn ultima_fila(c: &Connection) -> Resultado<i64> {
    db_chat::ultima_fila(c)
}

/// Mensajes de otros, sin leer y visibles para `yo`, llegados a esta PC después de `desde_fila` y en
/// orden de llegada. Los de una conversación silenciada en `ahora` solo salen si lo mencionan.
pub fn mensajes_para_avisar(
    c: &Connection,
    yo: &str,
    desde_fila: i64,
    ahora: &str,
) -> Resultado<Vec<AvisoChat>> {
    let yo = normalizar_email(yo);
    let nuevos = db_chat::sin_leer_desde_fila(c, &yo, desde_fila)?;
    if nuevos.is_empty() {
        return Ok(Vec::new());
    }
    let grupos = db_chat::grupos_de(c, &yo)?;
    let silenciados = db_chat::silenciados_de(c, &yo, ahora)?;
    let mut avisos = Vec::new();
    for (fila, m) in nuevos {
        let conversacion = m.conversacion_para(&yo).to_string();
        let titulo_conversacion = if conversacion == GRUPO_GENERAL {
            configuracion::leer(c, CLAVE_NOMBRE_PROYECTO)?
                .unwrap_or_else(|| "Chat del equipo".into())
        } else if conversacion.contains('@') {
            usuarios::buscar(c, &conversacion)?
                .map(|u| format!("{} {}", u.nombre, u.apellido).trim().to_string())
                .unwrap_or_else(|| conversacion.clone())
        } else if let Some(g) = grupos.iter().find(|g| g.id == conversacion) {
            g.nombre.clone()
        } else {
            continue;
        };
        let me_mencionan = m.menciones.contains(&yo);
        if silenciados.contains_key(&conversacion) && !me_mencionan {
            continue;
        }
        avisos.push(AvisoChat {
            fila,
            mensaje_id: m.id,
            conversacion,
            titulo_conversacion,
            de: m.de,
            texto: m.texto,
            fecha: m.fecha,
            me_mencionan,
        });
    }
    Ok(avisos)
}

/// Lista los ids/correos de las conversaciones con mensajes sin leer de `yo` (#119).
pub fn conversaciones_sin_leer(c: &Connection, yo: &str) -> Resultado<Vec<String>> {
    db_chat::conversaciones_sin_leer(c, &normalizar_email(yo))
}

/// Marca como leídos todos los mensajes visibles de `conversacion` para `yo` (local #119).
pub fn marcar_leido(c: &Connection, yo: &str, conversacion: &str) -> Resultado<usize> {
    let yo_norm = normalizar_email(yo);
    let conv = normalizar_conversacion(conversacion)?;
    exigir_acceso_conversacion(c, &yo_norm, &conv, false)?;
    db_chat::marcar_conversacion_leida(c, &yo_norm, &conv)
}

/// Oculta localmente una conversación para `yo` hasta el momento `ahora` (local #119).
pub fn eliminar(c: &Connection, yo: &str, conversacion: &str, ahora: &str) -> Resultado<()> {
    let yo_norm = normalizar_email(yo);
    let conv = normalizar_conversacion(conversacion)?;
    exigir_acceso_conversacion(c, &yo_norm, &conv, false)?;
    db_chat::marcar_conversacion_leida(c, &yo_norm, &conv)?;
    db_chat::eliminar_conversacion(c, &yo_norm, &conv, ahora)
}

#[cfg(test)]
mod tests {

    use tempfile::TempDir;

    use super::*;
    use crate::db::Db;

    use crate::modelo::Rol;

    const ANA: &str = "ana@estudio.com";
    const ZOE: &str = "zoe@estudio.com";
    const LEO: &str = "leo@estudio.com";
    const INTRUSO: &str = "intruso@fuera.com";
    const AHORA: &str = "2026-11-16T10:00:00.000Z";
    const HOY: &str = "2026-11-16";

    struct Escenario {
        _tmp: TempDir,
        db_a: Db,
        db_b: Db,
    }

    fn setup() -> Escenario {
        let tmp = TempDir::new().unwrap();
        let compartida = tmp.path().join("compartida");
        std::fs::create_dir_all(&compartida).unwrap();
        let local_a = tmp
            .path()
            .join("datos_a")
            .join("proyectos")
            .join("estudio-chat");
        let local_b = tmp
            .path()
            .join("datos_b")
            .join("proyectos")
            .join("estudio-chat");

        let db_a = Db::abrir(&local_a).unwrap();
        let db_b = Db::abrir(&local_b).unwrap();

        for (correo, rol) in [
            (ANA, Rol::Administrador),
            (ZOE, Rol::Desarrollador),
            (LEO, Rol::Tester),
        ] {
            let fila = usuarios::Usuario {
                email: correo.into(),
                nombre: correo.split('@').next().unwrap().into(),
                apellido: "Test".into(),
                rol,
                fecha_alta: HOY.into(),
            };
            usuarios::insertar(db_a.conexion(), &fila).unwrap();
            usuarios::insertar(db_b.conexion(), &fila).unwrap();
        }

        Escenario {
            _tmp: tmp,
            db_a,
            db_b,
        }
    }

    #[test]
    fn chat_grupos_privados_contador_y_eliminacion_local_viajan_por_ops() {
        let e = setup();

        // Validaciones al crear grupo y enviar mensaje.
        assert!(crear_grupo(e.db_a.conexion(), ANA, "  ", &[ZOE.into()], AHORA).is_err());
        assert!(crear_grupo(e.db_a.conexion(), ANA, "Arte", &[INTRUSO.into()], AHORA).is_err());
        assert!(enviar(e.db_a.conexion(), ANA, ANA, "Hola yo", AHORA).is_err());
        assert!(enviar(e.db_a.conexion(), ANA, INTRUSO, "Hola", AHORA).is_err());
        assert!(enviar(e.db_a.conexion(), ANA, GRUPO_GENERAL, "  ", AHORA).is_err());

        // Grupo creado por Ana con Zoe (Leo queda fuera).
        let grupo = crear_grupo(
            e.db_a.conexion(),
            ANA,
            "Arte 3D",
            &["ZOE@estudio.com".into(), ANA.into()],
            "2026-11-16T10:01:00.000Z",
        )
        .unwrap();
        assert_eq!(grupo.miembros, vec![ANA.to_string(), ZOE.to_string()]);
        assert_eq!(
            enviar(
                e.db_a.conexion(),
                LEO,
                &grupo.id,
                "No soy miembro",
                "2026-11-16T10:01:05.000Z",
            )
            .unwrap_err()
            .codigo(),
            "sin_permiso"
        );
        assert_eq!(
            marcar_leido(e.db_a.conexion(), LEO, &grupo.id)
                .unwrap_err()
                .codigo(),
            "sin_permiso"
        );

        // 2 mensajes en "grupo", 1 en grupo Arte 3D y 1 privado Ana -> Zoe.
        enviar(
            e.db_a.conexion(),
            ANA,
            GRUPO_GENERAL,
            "Buenos días equipo",
            "2026-11-16T10:01:10.000Z",
        )
        .unwrap();
        enviar(
            e.db_a.conexion(),
            ANA,
            GRUPO_GENERAL,
            "Revisen backlog",
            "2026-11-16T10:01:20.000Z",
        )
        .unwrap();
        enviar(
            e.db_a.conexion(),
            ANA,
            &grupo.id,
            "Modelos listos",
            "2026-11-16T10:01:30.000Z",
        )
        .unwrap();
        enviar(
            e.db_a.conexion(),
            ANA,
            "ZOE@estudio.com",
            "¿Puedes ver mi rama?",
            "2026-11-16T10:01:40.000Z",
        )
        .unwrap();

        // Quien envía ya los cuenta como leídos.
        assert!(conversaciones_sin_leer(e.db_a.conexion(), ANA)
            .unwrap()
            .is_empty());

        // Intruso no registrado se descarta al aplicar eventos.
        let falsa = Mensaje {
            id: "M-falso".into(),
            de: INTRUSO.into(),
            para: GRUPO_GENERAL.into(),
            texto: "Spam".into(),
            fecha: "2026-11-16T10:02:00.000Z".into(),
            ..Default::default()
        };
        assert_eq!(
            aplicar_evento(
                e.db_a.conexion(),
                &Evento::nuevo(
                    "enviar_chat",
                    None,
                    INTRUSO,
                    serde_json::to_value(&falsa).unwrap(),
                ),
            )
            .unwrap_err()
            .codigo(),
            "sin_permiso"
        );

        // B sincroniza vía ops/: cuenta conversaciones (no mensajes) por usuario.
        let ahora = DateTime::parse_from_rfc3339("2026-11-16T10:05:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let sync = crate::eventos::servidor_de_prueba::entregar(e.db_b.conexion(), ahora).unwrap();
        assert_eq!(sync.aplicados, 5);

        assert_eq!(
            conversaciones_sin_leer(e.db_b.conexion(), ZOE).unwrap(),
            vec![grupo.id.clone(), ANA.to_string(), GRUPO_GENERAL.to_string()]
        );
        assert_eq!(
            conversaciones_sin_leer(e.db_b.conexion(), LEO).unwrap(),
            vec![GRUPO_GENERAL.to_string()]
        );

        // Zoe marca leído solo en máquina B; en máquina A sigue sin leer para Zoe.
        assert_eq!(
            marcar_leido(e.db_b.conexion(), ZOE, GRUPO_GENERAL).unwrap(),
            2
        );
        assert_eq!(
            conversaciones_sin_leer(e.db_b.conexion(), ZOE).unwrap(),
            vec![grupo.id.clone(), ANA.to_string()]
        );
        assert_eq!(
            conversaciones_sin_leer(e.db_a.conexion(), ZOE)
                .unwrap()
                .len(),
            3
        );

        // Zoe elimina el privado con Ana en B: oculta lo previo y revive solo con un mensaje nuevo.
        eliminar(e.db_b.conexion(), ZOE, ANA, "2026-11-16T10:05:00.000Z").unwrap();
        let estado_zoe = obtener_estado(e.db_b.conexion(), ZOE, AHORA).unwrap();
        assert!(!estado_zoe
            .mensajes
            .iter()
            .any(|m| (m.de == ANA && m.para == ZOE) || (m.de == ZOE && m.para == ANA)));
        assert_eq!(estado_zoe.conversaciones_sin_leer, vec![grupo.id.clone()]);

        // Nuevo mensaje de Ana tras la eliminación revive el chat solo con ese mensaje.
        let m_nuevo = enviar(
            e.db_a.conexion(),
            ANA,
            ZOE,
            "Seguimos después de comida",
            "2026-11-16T10:06:00.000Z",
        )
        .unwrap();
        let ahora2 = DateTime::parse_from_rfc3339("2026-11-16T10:07:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        crate::eventos::servidor_de_prueba::entregar(e.db_b.conexion(), ahora2).unwrap();
        let revivida: Vec<_> = obtener_estado(e.db_b.conexion(), ZOE, AHORA)
            .unwrap()
            .mensajes
            .into_iter()
            .filter(|m| m.de == ANA && m.para == ZOE)
            .collect();
        assert_eq!(revivida.len(), 1);
        assert_eq!(revivida[0].id, m_nuevo.id);
    }

    fn entregar(db: &Db) -> crate::eventos::ResumenSincronizacion {
        crate::eventos::servidor_de_prueba::entregar(db.conexion(), Utc::now()).unwrap()
    }

    fn a_las(minuto: u32) -> String {
        format!("2026-11-16T10:{minuto:02}:00.000Z")
    }

    fn ids(estado: &EstadoChat) -> Vec<&str> {
        estado.mensajes.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn menciones_y_respuestas_se_validan_viajan_y_aceptan_mensajes_viejos() {
        let e = setup();
        let (a, b) = (e.db_a.conexion(), e.db_b.conexion());
        let grupo = crear_grupo(a, ANA, "Arte", &[ZOE.into()], &a_las(1)).unwrap();
        let otro = enviar(a, ANA, GRUPO_GENERAL, "General", &a_las(2)).unwrap();
        let primero = enviar(a, ANA, &grupo.id, "Hola", &a_las(3)).unwrap();

        // Leo no está en el grupo y el mensaje general no es de esta conversación.
        let con = |menciones: &[String], cita: Option<&str>| {
            enviar_con(a, ANA, &grupo.id, "Oye @Zoe", menciones, cita, &a_las(4))
        };
        assert!(con(&[LEO.into()], None).is_err());
        assert!(con(&[], Some(&otro.id)).is_err());
        assert!(con(&[], Some("M-nada")).is_err());
        let m = con(&["ZOE@estudio.com".into(), ZOE.into()], Some(&primero.id)).unwrap();
        assert_eq!(m.menciones, [ZOE]);
        assert!(enviar_con(a, ANA, ZOE, "Privado", &[LEO.into()], None, &a_las(5)).is_err());

        // En un privado se responde en los dos sentidos.
        let privado = enviar(a, ANA, ZOE, "¿Vienes?", &a_las(5)).unwrap();
        let vuelta = enviar_con(a, ZOE, ANA, "Voy", &[], Some(&privado.id), &a_las(6)).unwrap();
        assert!(enviar_con(a, LEO, ANA, "Yo", &[], Some(&privado.id), &a_las(6)).is_err());

        assert_eq!(entregar(&e.db_b).descartados, 0);
        assert_eq!(db_chat::buscar_mensaje(b, &m.id).unwrap(), Some(m.clone()));
        assert_eq!(
            db_chat::buscar_mensaje(b, &vuelta.id)
                .unwrap()
                .unwrap()
                .responde_a,
            Some(privado.id)
        );

        // Un mensaje de una versión anterior no trae los campos nuevos.
        let viejo = Evento::nuevo(
            "enviar_chat",
            None,
            ZOE,
            serde_json::json!({ "id": "M-viejo", "de": ZOE, "para": "grupo", "texto": "Hola",
                "fecha": a_las(7), "leidoPor": [ZOE] }),
        );
        aplicar_evento(b, &viejo).unwrap();
        aplicar_evento(b, &viejo).unwrap();
        let guardado = db_chat::buscar_mensaje(b, "M-viejo").unwrap().unwrap();
        assert!(guardado.menciones.is_empty() && guardado.responde_a.is_none());

        // De otra PC con menciones o citas que no valen: llega sin ellas.
        let raro = Mensaje {
            id: "M-raro".into(),
            de: ZOE.into(),
            para: grupo.id.clone(),
            texto: "Hola".into(),
            fecha: a_las(8),
            menciones: vec![LEO.into(), ANA.into()],
            responde_a: Some(otro.id),
            ..Default::default()
        };
        let ev = Evento::nuevo(
            "enviar_chat",
            None,
            ZOE,
            serde_json::to_value(&raro).unwrap(),
        );
        aplicar_evento(b, &ev).unwrap();
        let raro = db_chat::buscar_mensaje(b, "M-raro").unwrap().unwrap();
        assert_eq!((raro.menciones, raro.responde_a), (vec![ANA.into()], None));
    }

    #[test]
    fn el_mensaje_no_pasa_de_1000_caracteres() {
        let e = setup();
        let a = e.db_a.conexion();
        assert!(enviar(a, ANA, GRUPO_GENERAL, &"ñ".repeat(1000), AHORA).is_ok());
        assert!(enviar(a, ANA, GRUPO_GENERAL, &"ñ".repeat(1001), AHORA).is_err());
    }

    #[test]
    fn fijar_y_reaccionar_se_comparten_y_gana_el_ultimo_cambio() {
        let e = setup();
        let (a, b) = (e.db_a.conexion(), e.db_b.conexion());
        let grupo = crear_grupo(a, ANA, "Arte", &[ZOE.into()], &a_las(1)).unwrap();
        let m = enviar(a, ANA, &grupo.id, "Hola", &a_las(2)).unwrap();

        for error in [
            fijar(a, LEO, &m.id, true, &a_las(3)).unwrap_err(),
            reaccionar(a, LEO, &m.id, "👍", true, &a_las(3)).unwrap_err(),
        ] {
            assert_eq!(error.codigo(), "sin_permiso");
        }
        assert!(reaccionar(a, ANA, &m.id, "🦄", true, &a_las(3)).is_err());
        assert!(fijar(a, ANA, "M-nada", true, &a_las(3)).is_err());

        fijar(a, ANA, &m.id, true, &a_las(4)).unwrap();
        reaccionar(a, ANA, &m.id, "👍", true, &a_las(4)).unwrap();
        reaccionar(a, ANA, &m.id, "👍", true, &a_las(5)).unwrap();
        reaccionar(a, ANA, &m.id, "🎉", true, &a_las(5)).unwrap();
        entregar(&e.db_b);
        // El reloj de Zoe va atrasado: su cambio cuenta igual como el último.
        fijar(b, ZOE, &m.id, false, &a_las(1)).unwrap();
        reaccionar(b, ZOE, &m.id, "👍", true, &a_las(6)).unwrap();
        reaccionar(a, ANA, &m.id, "🎉", false, &a_las(7)).unwrap();
        entregar(&e.db_a);
        entregar(&e.db_b);

        // Repetido fuera de orden: no vuelve a fijar.
        aplicar_evento(
            b,
            &Evento::nuevo(
                "fijar_mensaje_chat",
                None,
                ANA,
                serde_json::json!({ "mensaje_id": m.id, "fijado": true, "fecha": a_las(4) }),
            ),
        )
        .unwrap();
        for c in [a, b] {
            let estado = obtener_estado(c, ZOE, AHORA).unwrap();
            assert!(estado.fijados.is_empty());
            let quienes: Vec<_> = estado
                .reacciones
                .iter()
                .map(|r| (r.usuario.as_str(), r.emoji.as_str()))
                .collect();
            assert_eq!(quienes, [(ANA, "👍"), (ZOE, "👍")]);
            assert!(obtener_estado(c, LEO, AHORA).unwrap().reacciones.is_empty());
        }
        fijar(a, ANA, &m.id, true, &a_las(9)).unwrap();
        entregar(&e.db_b);
        assert_eq!(obtener_estado(b, ZOE, AHORA).unwrap().fijados[0].por, ANA);
        assert!(obtener_estado(b, LEO, AHORA).unwrap().fijados.is_empty());

        // El autor es el del evento: alguien de fuera del grupo no puede fijar ni reaccionar.
        for (tipo, payload) in [
            (
                "fijar_mensaje_chat",
                serde_json::json!({ "mensaje_id": m.id, "fijado": false, "fecha": a_las(20), "usuario": ANA }),
            ),
            (
                "reaccionar_chat",
                serde_json::json!({ "mensaje_id": m.id, "emoji": "👍", "activa": true, "fecha": a_las(20), "usuario": ANA }),
            ),
        ] {
            let ev = Evento::nuevo(tipo, None, LEO, payload);
            assert_eq!(aplicar_evento(b, &ev).unwrap_err().codigo(), "sin_permiso");
        }
    }

    #[test]
    fn salir_y_agregar_a_un_grupo() {
        let e = setup();
        let (a, b) = (e.db_a.conexion(), e.db_b.conexion());
        let grupo = crear_grupo(a, ANA, "Arte", &[ZOE.into()], &a_las(1)).unwrap();
        let g = grupo.id.as_str();
        let previo = enviar(a, ANA, g, "Antes de Leo", &a_las(2)).unwrap();

        assert!(salir_de_grupo(a, ANA, GRUPO_GENERAL, &a_las(3)).is_err());
        assert_eq!(
            salir_de_grupo(a, LEO, g, &a_las(3)).unwrap_err().codigo(),
            "sin_permiso"
        );
        assert_eq!(
            agregar_a_grupo(a, LEO, g, &[LEO.into()], &a_las(3))
                .unwrap_err()
                .codigo(),
            "sin_permiso"
        );
        assert!(agregar_a_grupo(a, ANA, g, &[INTRUSO.into()], &a_las(3)).is_err());
        assert!(agregar_a_grupo(a, ANA, g, &[ZOE.into()], &a_las(3)).is_err());

        // Quien entra ve lo anterior, pero no le cuenta como nuevo.
        let con_leo = agregar_a_grupo(a, ANA, g, &[LEO.into()], &a_las(3)).unwrap();
        assert_eq!(con_leo.miembros, [ANA, LEO, ZOE]);
        entregar(&e.db_b);
        let estado = obtener_estado(b, LEO, AHORA).unwrap();
        assert_eq!(ids(&estado), [previo.id.as_str()]);
        assert!(estado.conversaciones_sin_leer.is_empty());
        enviar(b, LEO, g, "Gracias", &a_las(4)).unwrap();

        // Quien sale deja de verlo y de poder escribir; repetir la salida no falla.
        salir_de_grupo(b, LEO, g, &a_las(5)).unwrap();
        assert_eq!(entregar(&e.db_a).descartados, 0);
        let salida = Evento::nuevo(
            "salir_grupo_chat",
            None,
            LEO,
            serde_json::json!({ "grupo_id": g, "fecha": a_las(5) }),
        );
        let entrada = Evento::nuevo(
            "agregar_a_grupo_chat",
            None,
            ANA,
            serde_json::json!({ "grupo_id": g, "miembros": [LEO], "fecha": a_las(3) }),
        );
        for c in [a, b] {
            aplicar_evento(c, &salida).unwrap();
            aplicar_evento(c, &entrada).unwrap();
            let estado = obtener_estado(c, LEO, AHORA).unwrap();
            assert!(estado.grupos.is_empty() && estado.mensajes.is_empty());
            assert!(enviar(c, LEO, g, "¿Sigo?", &a_las(6)).is_err());
            assert!(fijar(c, LEO, &previo.id, true, &a_las(6)).is_err());
        }

        // Puede volver a entrar, y el grupo puede quedarse sin nadie.
        agregar_a_grupo(a, ZOE, g, &[LEO.into()], &a_las(1)).unwrap();
        for quien in [ANA, ZOE, LEO] {
            salir_de_grupo(a, quien, g, &a_las(8)).unwrap();
        }
        assert_eq!(entregar(&e.db_b).descartados, 0);
        for c in [a, b] {
            assert!(db_chat::buscar_grupo(c, g)
                .unwrap()
                .unwrap()
                .miembros
                .is_empty());
            assert!(obtener_estado(c, ANA, AHORA).unwrap().grupos.is_empty());
        }
    }

    #[test]
    fn silencio_y_avisos_por_orden_de_llegada() {
        let e = setup();
        let c = e.db_a.conexion();
        assert_eq!(ultima_fila(c).unwrap(), 0);
        let grupo = crear_grupo(c, ANA, "Arte", &[ZOE.into()], &a_las(1)).unwrap();
        let g = grupo.id.as_str();
        enviar(c, ANA, GRUPO_GENERAL, "Viejo", &a_las(20)).unwrap();
        let desde = ultima_fila(c).unwrap();
        let avisos = |yo: &str, ahora: &str| {
            mensajes_para_avisar(c, yo, desde, ahora)
                .unwrap()
                .into_iter()
                .map(|v| (v.conversacion, v.titulo_conversacion, v.me_mencionan))
                .collect::<Vec<_>>()
        };

        // Fecha más vieja que el anterior (se envió sin internet): avisa igual.
        enviar(c, ANA, ZOE, "Privado", &a_las(2)).unwrap();
        enviar(c, ANA, g, "Al grupo", &a_las(3)).unwrap();
        let privado = (ANA.to_string(), "ana Test".to_string(), false);
        let en_grupo = (g.to_string(), "Arte".to_string(), false);
        assert_eq!(avisos(ZOE, &a_las(4)), [privado.clone(), en_grupo.clone()]);
        assert!(avisos(ANA, &a_las(4)).is_empty());
        assert!(avisos(LEO, &a_las(4)).is_empty(), "no está en el grupo");

        assert!(silenciar(c, ZOE, g, Some(2), &a_las(4)).is_err());
        assert!(silenciar(c, LEO, g, None, &a_las(4)).is_err());
        silenciar(c, ZOE, g, Some(1), &a_las(4)).unwrap();
        assert_eq!(avisos(ZOE, &a_las(5)), std::slice::from_ref(&privado));
        // Vencido el silencio vuelve a avisar.
        assert_eq!(
            avisos(ZOE, "2026-11-16T11:04:00.000Z"),
            [privado.clone(), en_grupo.clone()]
        );

        silenciar(c, ZOE, g, None, &a_las(4)).unwrap();
        let estado = obtener_estado(c, ZOE, "2030-01-01T00:00:00.000Z").unwrap();
        assert_eq!(estado.silenciados.get(g), Some(&None));
        assert!(obtener_estado(c, ANA, AHORA)
            .unwrap()
            .silenciados
            .is_empty());
        let mencion = enviar_con(c, ANA, g, "@Zoe mira", &[ZOE.into()], None, &a_las(6)).unwrap();
        let con_mencion = (g.to_string(), "Arte".to_string(), true);
        assert_eq!(
            avisos(ZOE, &a_las(7)),
            [privado.clone(), con_mencion.clone()]
        );
        quitar_silencio(c, ZOE, g).unwrap();
        assert_eq!(
            avisos(ZOE, &a_las(7)),
            [privado.clone(), en_grupo, con_mencion]
        );

        let ultimo = mensajes_para_avisar(c, ZOE, desde, AHORA)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(
            (ultimo.fila, ultimo.mensaje_id),
            (ultima_fila(c).unwrap(), mencion.id)
        );
        marcar_leido(c, ZOE, g).unwrap();
        assert_eq!(avisos(ZOE, &a_las(7)), [privado]);
    }

    #[test]
    fn la_foto_del_proyecto_lleva_lo_compartido_y_no_los_silencios() {
        let e = setup();
        let a = e.db_a.conexion();
        let grupo = crear_grupo(a, ANA, "Arte", &[ZOE.into()], &a_las(1)).unwrap();
        let m = enviar_con(a, ANA, &grupo.id, "@Zoe", &[ZOE.into()], None, &a_las(2)).unwrap();
        fijar(a, ANA, &m.id, true, &a_las(3)).unwrap();
        reaccionar(a, ANA, &m.id, "✅", true, &a_las(3)).unwrap();
        salir_de_grupo(a, ANA, &grupo.id, &a_las(4)).unwrap();
        silenciar(a, ZOE, &grupo.id, None, &a_las(4)).unwrap();

        let foto = crate::eventos::importacion::foto(a).unwrap();
        assert!(foto["tablas"].get("chats_silenciados").is_none());
        let b = e.db_b.conexion();
        let tx = b.unchecked_transaction().unwrap();
        let ev = Evento::nuevo(crate::eventos::importacion::TIPO, None, ANA, foto);
        assert_eq!(
            crate::eventos::importacion::aplicar(&tx, &ev).unwrap(),
            crate::eventos::Aplicacion::Aplicado
        );
        tx.commit().unwrap();
        let estado = obtener_estado(b, ZOE, AHORA).unwrap();
        assert_eq!(estado.grupos[0].miembros, [ZOE]);
        assert_eq!(estado.mensajes[0].menciones, [ZOE]);
        assert_eq!((estado.fijados.len(), estado.reacciones.len()), (1, 1));
        assert!(estado.silenciados.is_empty());
    }

    /// **Prueba en el entorno real** (CLAUDE.md, issue #119): contra
    /// `BranchBoard-Pruebas/BranchBoard-Pruebas@MiguelM17@unity` + OneDrive real,
    /// ejerce todos los comandos Tauri del chat (`crear_grupo_chat_en`, `enviar_chat_en`,
    /// `obtener_chat_en`, `conversaciones_sin_leer_en`, `marcar_chat_leido_en`,
    /// `eliminar_chat_en`):
    /// 1. Crea Desarrollador y Tester; crea un grupo excluyendo al Tester y valida rechazo
    ///    de lectura/envío para no miembros.
    /// 2. Envía mensajes al grupo general `"grupo"`, al grupo creado y en privado, más un
    ///    evento falsificado en OneDrive para verificar descarte.
    /// 3. Sincroniza en máquina B vía OneDrive y valida contador por conversaciones,
    ///    aislamiento local de `marcar_chat_leido_en` / `eliminar_chat_en` y resurgimiento
    ///    del chat eliminado al llegar un mensaje nuevo.
    ///
    /// Al terminar borra workspace y subcarpeta en OneDrive.
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_chat() {
        use crate::cm::Comando;
        use crate::comandos::acceso::entrar_en;
        use crate::comandos::chat::{
            agregar_a_grupo_chat_en, conversaciones_sin_leer_en, crear_grupo_chat_en,
            eliminar_chat_en, enviar_chat_con_en, enviar_chat_en, fijar_mensaje_chat_en,
            marcar_chat_leido_en, obtener_chat_en, quitar_silencio_chat_en, reaccionar_chat_en,
            salir_grupo_chat_en, silenciar_chat_en,
        };
        use crate::comandos::datos::carpeta_abierta;
        use crate::estado::AppState;

        use crate::modelo::hoy_local;

        const TESTER: &str = "tester119@estudio.com";

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let nube_tmp = tempfile::tempdir().unwrap();
        let nube = nube_tmp.path().to_path_buf();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let compartida = nube.join(format!("BranchBoard-prueba-119-{sufijo}"));
        std::fs::create_dir_all(&compartida).unwrap();

        let estado_a = AppState::default();
        let ws_a = tempfile::tempdir().unwrap();
        let datos_a = tempfile::tempdir().unwrap();
        let maquina_b = tempfile::tempdir().unwrap();
        let ruta_ws = ws_a.path().to_string_lossy().to_string();

        Comando::cm()
            .args(["workspace", "create"])
            .arg(format!("bb-prueba-119-{sufijo}"))
            .arg(&ruta_ws)
            .arg(format!("rep:{repo}@{org}@unity"))
            .exigir_exito(&estado_a)
            .unwrap();

        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            entrar_en(&estado_a, datos_a.path(), ws_a.path()).unwrap();
            let local_a = carpeta_abierta(&estado_a).unwrap();
            let local_b = maquina_b
                .path()
                .join("proyectos")
                .join(local_a.file_name().unwrap());

            let admin_fila = estado_a
                .con_db(|db| {
                    let todos = usuarios::listar(db.conexion())?;
                    Ok(todos.into_iter().next().unwrap())
                })
                .unwrap();

            let db_b = Db::abrir(&local_b).unwrap();
            usuarios::insertar(db_b.conexion(), &admin_fila).unwrap();

            let hoy_real = hoy_local();
            let pausa = || std::thread::sleep(std::time::Duration::from_millis(5));
            let ahora_pausa = || {
                pausa();
                crate::modelo::ahora_iso()
            };

            estado_a
                .con_db(|db_a| {
                    for (correo, rol) in [(ZOE, Rol::Desarrollador), (TESTER, Rol::Tester)] {
                        Ok::<_, crate::error::Error>({
                            let u = crate::identidad::equipo::alta_de_prueba(
                                db_a.conexion(),
                                correo,
                                rol,
                                &hoy_real,
                            );
                            crate::db::usuarios::insertar(db_b.conexion(), &u).unwrap();
                            u
                        })?;
                    }
                    Ok(())
                })
                .unwrap();

            // 1. Admin crea grupo con Zoe y envía a general, grupo y privado con Zoe.
            pausa();
            let grupo = crear_grupo_chat_en(&estado_a, "Programación", &[ZOE.to_string()]).unwrap();
            assert!(grupo.miembros.contains(&admin_fila.email));
            assert!(grupo.miembros.contains(&ZOE.to_string()));

            pausa();
            enviar_chat_en(&estado_a, GRUPO_GENERAL, "Mensaje general 1").unwrap();
            pausa();
            enviar_chat_en(&estado_a, GRUPO_GENERAL, "Mensaje general 2").unwrap();
            pausa();
            enviar_chat_en(&estado_a, &grupo.id, "Mensaje en Programación").unwrap();
            pausa();
            enviar_chat_en(&estado_a, ZOE, "Hola Zoe en privado").unwrap();

            // Admin ya contó todo lo suyo como leído.
            assert!(conversaciones_sin_leer_en(&estado_a).unwrap().is_empty());

            // Tester no pertenece a `grupo` -> bloqueado al enviar/marcar; en cambio sí responde en "grupo".
            estado_a.fijar_usuario(Some(TESTER));
            pausa();
            assert_eq!(
                enviar_chat_en(&estado_a, &grupo.id, "Intento ajeno")
                    .unwrap_err()
                    .codigo(),
                "sin_permiso"
            );
            assert_eq!(
                conversaciones_sin_leer_en(&estado_a).unwrap(),
                vec![GRUPO_GENERAL.to_string()]
            );
            assert_eq!(marcar_chat_leido_en(&estado_a, GRUPO_GENERAL).unwrap(), 2);
            assert!(conversaciones_sin_leer_en(&estado_a).unwrap().is_empty());

            // Eliminar chat localmente oculta en A, mientras Zoe sigue viendo el historial.
            estado_a.fijar_usuario(Some(ZOE));
            pausa();
            let mut esperadas_zoe = vec![
                grupo.id.clone(),
                admin_fila.email.clone(),
                GRUPO_GENERAL.to_string(),
            ];
            esperadas_zoe.sort();
            assert_eq!(
                conversaciones_sin_leer_en(&estado_a).unwrap(),
                esperadas_zoe
            );
            pausa();
            eliminar_chat_en(&estado_a, &admin_fila.email).unwrap();
            assert_eq!(
                conversaciones_sin_leer_en(&estado_a).unwrap(),
                vec![grupo.id.clone(), GRUPO_GENERAL.to_string()]
            );

            // Admin manda otro mensaje privado -> revive el chat eliminado de Zoe en A.
            estado_a.fijar_usuario(Some(&admin_fila.email));
            pausa();
            let revive = enviar_chat_en(&estado_a, ZOE, "Reactivando hilo").unwrap();

            // Inyectamos un evento falsificado de intruso en OneDrive.
            let mut ev_falso = Evento::nuevo(
                "enviar_chat",
                None,
                INTRUSO,
                serde_json::to_value(&Mensaje {
                    id: "M-intruso-real".into(),
                    de: INTRUSO.into(),
                    para: GRUPO_GENERAL.into(),
                    texto: "Falso".into(),
                    fecha: ahora_pausa(),
                    ..Default::default()
                })
                .unwrap(),
            );
            ev_falso.timestamp = crate::modelo::ahora_iso();
            crate::eventos::servidor_de_prueba::agregar(&ev_falso);

            std::thread::sleep(std::time::Duration::from_secs(2));

            // 2. Máquina B sincroniza desde OneDrive.
            let ahora = Utc::now() + chrono::Duration::minutes(1);
            let sync_b =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            println!("B sincroniza chat por el servidor de prueba: {sync_b:?}");
            assert_eq!(sync_b.descartados, 1);

            let estado_zoe_b = obtener_estado(db_b.conexion(), ZOE, AHORA).unwrap();
            assert_eq!(estado_zoe_b.grupos.len(), 1);
            assert_eq!(estado_zoe_b.conversaciones_sin_leer, esperadas_zoe);

            // En A (donde Zoe había eliminado antes de `revive`), Zoe solo ve `revive` en el privado.
            estado_a.fijar_usuario(Some(ZOE));
            let priv_zoe_a: Vec<_> = obtener_chat_en(&estado_a)
                .unwrap()
                .mensajes
                .into_iter()
                .filter(|m| m.de == admin_fila.email && m.para == ZOE)
                .collect();
            assert_eq!(priv_zoe_a.len(), 1);
            assert_eq!(priv_zoe_a[0].id, revive.id);

            // 3. Lo de #336: Zoe cita, menciona, fija y reacciona; agrega al Tester y sale del grupo.
            pausa();
            let mencion = enviar_chat_con_en(
                &estado_a,
                &admin_fila.email,
                "Listo, mira esto",
                std::slice::from_ref(&admin_fila.email),
                Some(&revive.id),
            )
            .unwrap();
            fijar_mensaje_chat_en(&estado_a, &revive.id, true).unwrap();
            reaccionar_chat_en(&estado_a, &revive.id, "👍", true).unwrap();
            silenciar_chat_en(&estado_a, &grupo.id, Some(8)).unwrap();
            assert!(obtener_chat_en(&estado_a)
                .unwrap()
                .silenciados
                .contains_key(&grupo.id));
            quitar_silencio_chat_en(&estado_a, &grupo.id).unwrap();
            pausa();
            agregar_a_grupo_chat_en(&estado_a, &grupo.id, &[TESTER.to_string()]).unwrap();
            pausa();
            salir_grupo_chat_en(&estado_a, &grupo.id).unwrap();
            assert!(obtener_chat_en(&estado_a).unwrap().grupos.is_empty());

            let sync_b = crate::eventos::servidor_de_prueba::entregar(
                db_b.conexion(),
                Utc::now() + chrono::Duration::minutes(2),
            )
            .unwrap();
            assert_eq!((sync_b.aplicados, sync_b.descartados), (5, 0));
            let admin_b = obtener_estado(db_b.conexion(), &admin_fila.email, AHORA).unwrap();
            assert_eq!(admin_b.fijados[0].mensaje_id, revive.id);
            assert_eq!(admin_b.reacciones[0].usuario, ZOE);
            let llegada = admin_b
                .mensajes
                .iter()
                .find(|m| m.id == mencion.id)
                .unwrap();
            assert_eq!(llegada.responde_a.as_deref(), Some(revive.id.as_str()));
            assert!(!admin_b.grupos[0].miembros.contains(&ZOE.to_string()));
            assert!(admin_b.grupos[0].miembros.contains(&TESTER.to_string()));
        }));

        estado_a.cerrar_proyecto();
        let _ = Comando::cm()
            .args(["workspace", "delete"])
            .arg(&ruta_ws)
            .ejecutar(&estado_a);
        let _ = std::fs::remove_dir_all(&compartida);
        println!("subcarpeta de prueba borrada: {}", !compartida.exists());
        if let Err(p) = resultado {
            std::panic::resume_unwind(p);
        }
    }
}
