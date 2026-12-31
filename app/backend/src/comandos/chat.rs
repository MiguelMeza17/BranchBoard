//! Comandos Tauri del chat interno del equipo (issue #119).

use tauri::State;

use crate::chat::{self, EstadoChat};
use crate::db::chat::{GrupoChat, Mensaje};
use crate::error::Resultado;
use crate::estado::AppState;
use crate::modelo::ahora_iso;

/// Devuelve grupos, mensajes visibles, eliminaciones locales y conversaciones sin leer (#119).
#[tauri::command]
pub fn obtener_chat(estado: State<'_, AppState>) -> Resultado<EstadoChat> {
    obtener_chat_en(&estado)
}

/// Versión sin envoltorio Tauri de [`obtener_chat`].
pub fn obtener_chat_en(estado: &AppState) -> Resultado<EstadoChat> {
    let yo = estado.exigir_permiso("obtener_chat")?;
    estado.con_db(|db| chat::obtener_estado(db.conexion(), &yo.email, &ahora_iso()))
}

/// Conversaciones con al menos un mensaje sin leer del usuario actual (#119).
#[tauri::command]
pub fn conversaciones_sin_leer(estado: State<'_, AppState>) -> Resultado<Vec<String>> {
    conversaciones_sin_leer_en(&estado)
}

/// Versión sin envoltorio Tauri de [`conversaciones_sin_leer`].
pub fn conversaciones_sin_leer_en(estado: &AppState) -> Resultado<Vec<String>> {
    let yo = estado.exigir_permiso("conversaciones_sin_leer")?;
    estado.con_db(|db| chat::conversaciones_sin_leer(db.conexion(), &yo.email))
}

/// Envía un mensaje a `"grupo"`, a un grupo creado o en privado a un compañero (#119), con las
/// personas mencionadas y el mensaje al que responde (#336).
#[tauri::command]
pub fn enviar_chat(
    estado: State<'_, AppState>,
    para: String,
    texto: String,
    menciones: Option<Vec<String>>,
    responde_a: Option<String>,
) -> Resultado<Mensaje> {
    enviar_chat_con_en(
        &estado,
        &para,
        &texto,
        &menciones.unwrap_or_default(),
        responde_a.as_deref(),
    )
}

/// [`enviar_chat_con_en`] sin menciones ni respuesta.
pub fn enviar_chat_en(estado: &AppState, para: &str, texto: &str) -> Resultado<Mensaje> {
    enviar_chat_con_en(estado, para, texto, &[], None)
}

/// Versión sin envoltorio Tauri de [`enviar_chat`].
pub fn enviar_chat_con_en(
    estado: &AppState,
    para: &str,
    texto: &str,
    menciones: &[String],
    responde_a: Option<&str>,
) -> Resultado<Mensaje> {
    let yo = estado.exigir_permiso("enviar_chat")?;
    estado.con_db(|db| {
        chat::enviar_con(
            db.conexion(),
            &yo.email,
            para,
            texto,
            menciones,
            responde_a,
            &ahora_iso(),
        )
    })
}

/// Crea un grupo de chat con los miembros indicados (siempre incluye al creador, #119).
#[tauri::command]
pub fn crear_grupo_chat(
    estado: State<'_, AppState>,
    nombre: String,
    miembros: Vec<String>,
) -> Resultado<GrupoChat> {
    crear_grupo_chat_en(&estado, &nombre, &miembros)
}

/// Versión sin envoltorio Tauri de [`crear_grupo_chat`].
pub fn crear_grupo_chat_en(
    estado: &AppState,
    nombre: &str,
    miembros: &[String],
) -> Resultado<GrupoChat> {
    let yo = estado.exigir_permiso("crear_grupo_chat")?;
    estado.con_db(|db| chat::crear_grupo(db.conexion(), &yo.email, nombre, miembros, &ahora_iso()))
}

/// Marca como leídos todos los mensajes de una conversación para esta máquina (local #119).
#[tauri::command]
pub fn marcar_chat_leido(estado: State<'_, AppState>, conversacion: String) -> Resultado<usize> {
    marcar_chat_leido_en(&estado, &conversacion)
}

/// Versión sin envoltorio Tauri de [`marcar_chat_leido`].
pub fn marcar_chat_leido_en(estado: &AppState, conversacion: &str) -> Resultado<usize> {
    let yo = estado.exigir_permiso("marcar_chat_leido")?;
    estado.con_db(|db| chat::marcar_leido(db.conexion(), &yo.email, conversacion))
}

/// Oculta una conversación en esta máquina dejando visibles futuros mensajes (local #119).
#[tauri::command]
pub fn eliminar_chat(estado: State<'_, AppState>, conversacion: String) -> Resultado<()> {
    eliminar_chat_en(&estado, &conversacion)
}

/// Versión sin envoltorio Tauri de [`eliminar_chat`].
pub fn eliminar_chat_en(estado: &AppState, conversacion: &str) -> Resultado<()> {
    let yo = estado.exigir_permiso("eliminar_chat")?;
    estado.con_db(|db| chat::eliminar(db.conexion(), &yo.email, conversacion, &ahora_iso()))
}

/// Silencia una conversación en esta máquina: 1 u 8 horas, o siempre si no se indican (local, #336).
#[tauri::command]
pub fn silenciar_chat(
    estado: State<'_, AppState>,
    conversacion: String,
    horas: Option<u32>,
) -> Resultado<()> {
    silenciar_chat_en(&estado, &conversacion, horas)
}

/// Versión sin envoltorio Tauri de [`silenciar_chat`].
pub fn silenciar_chat_en(
    estado: &AppState,
    conversacion: &str,
    horas: Option<u32>,
) -> Resultado<()> {
    let yo = estado.exigir_permiso("silenciar_chat")?;
    estado.con_db(|db| chat::silenciar(db.conexion(), &yo.email, conversacion, horas, &ahora_iso()))
}

/// Quita el silencio de una conversación en esta máquina (local, #336).
#[tauri::command]
pub fn quitar_silencio_chat(estado: State<'_, AppState>, conversacion: String) -> Resultado<()> {
    quitar_silencio_chat_en(&estado, &conversacion)
}

/// Versión sin envoltorio Tauri de [`quitar_silencio_chat`].
pub fn quitar_silencio_chat_en(estado: &AppState, conversacion: &str) -> Resultado<()> {
    let yo = estado.exigir_permiso("quitar_silencio_chat")?;
    estado.con_db(|db| chat::quitar_silencio(db.conexion(), &yo.email, conversacion))
}

/// Fija o quita un mensaje para toda la conversación (#336).
#[tauri::command]
pub fn fijar_mensaje_chat(
    estado: State<'_, AppState>,
    mensaje_id: String,
    fijado: bool,
) -> Resultado<()> {
    fijar_mensaje_chat_en(&estado, &mensaje_id, fijado)
}

/// Versión sin envoltorio Tauri de [`fijar_mensaje_chat`].
pub fn fijar_mensaje_chat_en(estado: &AppState, mensaje_id: &str, fijado: bool) -> Resultado<()> {
    let yo = estado.exigir_permiso("fijar_mensaje_chat")?;
    estado.con_db(|db| chat::fijar(db.conexion(), &yo.email, mensaje_id, fijado, &ahora_iso()))
}

/// Pone o quita una reacción propia en un mensaje (#336).
#[tauri::command]
pub fn reaccionar_chat(
    estado: State<'_, AppState>,
    mensaje_id: String,
    emoji: String,
    activa: bool,
) -> Resultado<()> {
    reaccionar_chat_en(&estado, &mensaje_id, &emoji, activa)
}

/// Versión sin envoltorio Tauri de [`reaccionar_chat`].
pub fn reaccionar_chat_en(
    estado: &AppState,
    mensaje_id: &str,
    emoji: &str,
    activa: bool,
) -> Resultado<()> {
    let yo = estado.exigir_permiso("reaccionar_chat")?;
    estado.con_db(|db| {
        chat::reaccionar(
            db.conexion(),
            &yo.email,
            mensaje_id,
            emoji,
            activa,
            &ahora_iso(),
        )
    })
}

/// Saca al usuario actual de un grupo creado por el equipo (#336).
#[tauri::command]
pub fn salir_grupo_chat(estado: State<'_, AppState>, grupo: String) -> Resultado<()> {
    salir_grupo_chat_en(&estado, &grupo)
}

/// Versión sin envoltorio Tauri de [`salir_grupo_chat`].
pub fn salir_grupo_chat_en(estado: &AppState, grupo: &str) -> Resultado<()> {
    let yo = estado.exigir_permiso("salir_grupo_chat")?;
    estado.con_db(|db| chat::salir_de_grupo(db.conexion(), &yo.email, grupo, &ahora_iso()))
}

/// Agrega personas a un grupo del que se es miembro (#336).
#[tauri::command]
pub fn agregar_a_grupo_chat(
    estado: State<'_, AppState>,
    grupo: String,
    miembros: Vec<String>,
) -> Resultado<GrupoChat> {
    agregar_a_grupo_chat_en(&estado, &grupo, &miembros)
}

/// Versión sin envoltorio Tauri de [`agregar_a_grupo_chat`].
pub fn agregar_a_grupo_chat_en(
    estado: &AppState,
    grupo: &str,
    miembros: &[String],
) -> Resultado<GrupoChat> {
    let yo = estado.exigir_permiso("agregar_a_grupo_chat")?;
    estado
        .con_db(|db| chat::agregar_a_grupo(db.conexion(), &yo.email, grupo, miembros, &ahora_iso()))
}
