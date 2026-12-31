//! Comandos Tauri de tareas (issues #95, #96): `listar_tareas`, `crear_tarea`,
//! `crear_tarea_con_subtareas`, `editar_tarea` y `tomar_tarea`.

use tauri::State;

use crate::comentarios::{self, Comentario};
use crate::db::commits::{CambioPrestado, Commit};
use crate::db::ediciones::EdicionPendiente;
use crate::db::tareas::Tarea;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::modelo::{ahora_iso, ahora_local_segundo, hoy_local, EstadoTarea, TipoTarea};
use crate::ramas;
use crate::servidor::{conectar, LlaveroSistema};
use crate::tareas::{
    self, AutorTarea, CambiosTarea, ConflictoMerge, DatosCheckin, DatosNuevaTarea,
    DatosNuevaTareaConSubtareas, DatosRamaDesdeEspera, DatosTraerCambios, PendientesRama,
    ResultadoAutorizacion, ResultadoCambioEstado, ResultadoProponerEdicion,
};
use crate::unity::{self, ResultadoAbrirUnity};

/// Resultado de `eliminar_definitivamente`.
#[derive(Debug, serde::Serialize)]
pub struct Purga {
    pub tareas: Vec<Tarea>,
    /// Ramas que Unity VC no dejó borrar (ya mergeadas, prestadas o en uso): siguen en el servidor.
    pub ramas_sin_borrar: Vec<String>,
}

/// Corre `f` con la base y quien pide `comando` (si su rol lo permite).
fn con_ops<T>(
    estado: &AppState,
    comando: &str,
    f: impl FnOnce(&rusqlite::Connection, &AutorTarea<'_>) -> Resultado<T>,
) -> Resultado<T> {
    let yo = estado.exigir_permiso(comando)?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };
    estado.con_db(|db| f(db.conexion(), &autor))
}

/// Todas las tareas del proyecto abierto (incluye las de la Papelera y el campo
/// calculado `edicion_pendiente`).
#[tauri::command]
pub fn listar_tareas(estado: State<'_, AppState>) -> Resultado<Vec<Tarea>> {
    listar_tareas_en(&estado)
}

/// Lo mismo que [`listar_tareas`], sin el envoltorio de Tauri.
pub fn listar_tareas_en(estado: &AppState) -> Resultado<Vec<Tarea>> {
    let _yo = estado.exigir_permiso("listar_tareas")?;
    estado.con_db(|db| tareas::listar(db.conexion()))
}

#[tauri::command]
pub fn crear_tarea(estado: State<'_, AppState>, datos: DatosNuevaTarea) -> Resultado<Tarea> {
    crear_tarea_en(&estado, &datos)
}

/// Lo mismo que [`crear_tarea`], sin el envoltorio de Tauri.
pub fn crear_tarea_en(estado: &AppState, datos: &DatosNuevaTarea) -> Resultado<Tarea> {
    con_ops(estado, "crear_tarea", |c, autor| {
        tareas::crear(c, autor, datos, &ahora_iso(), &hoy_local())
    })
}

#[tauri::command]
pub fn crear_tarea_con_subtareas(
    estado: State<'_, AppState>,
    datos: DatosNuevaTareaConSubtareas,
) -> Resultado<Vec<Tarea>> {
    crear_tarea_con_subtareas_en(&estado, &datos)
}

/// Lo mismo que [`crear_tarea_con_subtareas`], sin el envoltorio de Tauri.
pub fn crear_tarea_con_subtareas_en(
    estado: &AppState,
    datos: &DatosNuevaTareaConSubtareas,
) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "crear_tarea_con_subtareas", |c, autor| {
        tareas::crear_con_subtareas(c, autor, datos, &ahora_iso(), &hoy_local())
    })
}

#[tauri::command]
pub fn editar_tarea(
    estado: State<'_, AppState>,
    id: String,
    campos: CambiosTarea,
) -> Resultado<Tarea> {
    editar_tarea_en(&estado, &id, &campos)
}

/// Lo mismo que [`editar_tarea`], sin el envoltorio de Tauri.
pub fn editar_tarea_en(estado: &AppState, id: &str, campos: &CambiosTarea) -> Resultado<Tarea> {
    con_ops(estado, "editar_tarea", |c, autor| {
        tareas::editar(c, autor, id, campos, &ahora_iso())
    })
}

/// `mover_tarea(id, padre_id)`: mete una tarea que ya existe dentro de otra (#330).
#[tauri::command]
pub fn mover_tarea(
    estado: State<'_, AppState>,
    id: String,
    padre_id: String,
) -> Resultado<Vec<Tarea>> {
    mover_tarea_en(&estado, &id, &padre_id)
}

/// Lo mismo que [`mover_tarea`], sin el envoltorio de Tauri.
pub fn mover_tarea_en(estado: &AppState, id: &str, padre_id: &str) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "mover_tarea", |c, autor| {
        tareas::mover(c, autor, id, padre_id, &ahora_iso())
    })
}

/// `tomar_tarea(id)`: todos los roles (Colaborador externo solo en tareas
/// individuales). Crea en Unity VC las ramas que falten en la cadena (desde la
/// tarea general hasta `id`), cambia el workspace local a la rama de `id` con
/// `cm switch`, y publica el evento `tomar_tarea` en `ops/`.
/// Devuelve todas las tareas de la cadena actualizadas.
#[tauri::command]
pub async fn tomar_tarea(
    estado: State<'_, AppState>,
    id: String,
    llevar_cambios: Option<bool>,
) -> Resultado<Vec<Tarea>> {
    tomar_llevando_en(&estado, &id, llevar_cambios.unwrap_or(false))
}

/// Lo mismo que [`tomar_tarea`], sin el envoltorio de Tauri (para pruebas en el
/// entorno real).
pub fn tomar_en(estado: &AppState, id: &str) -> Resultado<Vec<Tarea>> {
    tomar_llevando_en(estado, id, false)
}

/// [`tomar_en`]; con `llevar_cambios`, los cambios sin enviar de la carpeta se van a la rama tomada.
pub fn tomar_llevando_en(
    estado: &AppState,
    id: &str,
    llevar_cambios: bool,
) -> Resultado<Vec<Tarea>> {
    let yo = estado.exigir_permiso("tomar_tarea")?;
    let workspace = estado.workspace_abierto()?;
    let repo = estado.repo_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let cadena = estado.con_db(|db| tareas::cadena_para_tomar(db.conexion(), &autor, id))?;

    // Antes de crear nada en el servidor, revisamos que el workspace pueda cambiar de rama.
    if llevar_cambios {
        // La rama que falte nace de la última que ya existe en la cadena, o de dev.
        let base = cadena.iter().rev().find_map(|t| t.rama.as_deref());
        ramas::comprobar_que_se_pueden_llevar(estado, &workspace, base.unwrap_or(ramas::RAMA_DEV))?;
    } else {
        let pendientes = ramas::cambios_pendientes(estado, &workspace)?;
        if !pendientes.is_empty() {
            return Err(Error::CambiosSinEnviar(pendientes.len()));
        }
    }

    let cliente = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?;
    let creadas = ramas::crear_ramas_de_cadena(&cliente, &repo.repo, &cadena)?;

    let id_limpio = id.trim();
    let rama_final = creadas
        .iter()
        .find(|(tid, _)| tid == id_limpio)
        .map(|(_, r)| r.name.clone())
        .or_else(|| cadena.last().and_then(|t| t.rama.clone()))
        .ok_or_else(|| Error::Interno("No se determinó la rama de la tarea tomada".into()))?;

    if llevar_cambios {
        ramas::cambiar_a_rama_llevando_cambios(estado, &workspace, &rama_final)?;
    } else {
        ramas::cambiar_a_rama(estado, &workspace, &rama_final)?;
    }

    estado
        .con_db(|db| tareas::registrar_toma(db.conexion(), &autor, &cadena, &creadas, &ahora_iso()))
}

/// `volver_a_dev()`: cambia el workspace local a `/main/dev` (`cm switch`).
/// Se usa desde la notificación de doble toma revertida ("Volver mi workspace a dev", #97).
#[tauri::command]
pub async fn volver_a_dev(estado: State<'_, AppState>) -> Resultado<String> {
    let _yo = estado.exigir_permiso("volver_a_dev")?;
    let workspace = estado.workspace_abierto()?;
    let actual = ramas::cambiar_a_rama(&estado, &workspace, ramas::RAMA_DEV)?;
    Ok(actual.rama)
}

/// `asignar_tarea(id, email)`: Líder/Admin asigna la tarea a otra persona (#98).
/// Crea en Unity VC las ramas que falten (sin tocar el workspace de quien asigna),
/// publica el evento `asignar_tarea` en `ops/` y genera notificación `tarea_asignada`.
#[tauri::command]
pub async fn asignar_tarea(
    estado: State<'_, AppState>,
    id: String,
    email: String,
) -> Resultado<Vec<Tarea>> {
    asignar_en(&estado, &id, &email)
}

/// Lo mismo que [`asignar_tarea`], sin el envoltorio de Tauri (para pruebas en el
/// entorno real).
pub fn asignar_en(estado: &AppState, id: &str, email_destinatario: &str) -> Resultado<Vec<Tarea>> {
    let yo = estado.exigir_permiso("asignar_tarea")?;
    let repo = estado.repo_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let cadena = estado
        .con_db(|db| tareas::cadena_para_asignar(db.conexion(), &autor, id, email_destinatario))?;

    let creadas = if cadena.iter().any(|p| p.rama.is_none()) {
        let cliente = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?;
        ramas::crear_ramas_de_cadena(&cliente, &repo.repo, &cadena)?
    } else {
        Vec::new()
    };

    estado.con_db(|db| {
        tareas::registrar_asignacion(
            db.conexion(),
            &autor,
            &cadena,
            &creadas,
            email_destinatario,
            &ahora_iso(),
        )
    })
}

/// `desasignar_tarea(id)`: suelta una tarea (todos los roles) si ni ella ni sus
/// subtareas tienen check-ins (#98).
#[tauri::command]
pub async fn desasignar_tarea(estado: State<'_, AppState>, id: String) -> Resultado<Tarea> {
    desasignar_en(&estado, &id)
}

/// "Nadie" en el selector de Asignar (Líder/Administrador): ver [`tareas::quitar_responsable`].
#[tauri::command]
pub async fn quitar_responsable(estado: State<'_, AppState>, id: String) -> Resultado<Tarea> {
    quitar_responsable_en(&estado, &id)
}

pub fn quitar_responsable_en(estado: &AppState, id: &str) -> Resultado<Tarea> {
    con_ops(estado, "quitar_responsable", |c, autor| {
        tareas::quitar_responsable(c, autor, id, &ahora_iso())
    })
}

/// Lo mismo que [`desasignar_tarea`], sin el envoltorio de Tauri.
pub fn desasignar_en(estado: &AppState, id: &str) -> Resultado<Tarea> {
    con_ops(estado, "desasignar_tarea", |c, autor| {
        tareas::desasignar(c, autor, id, &ahora_iso())
    })
}

/// `cambiar_estado(id, estado)`: cambia el estado de una tarea con todas las
/// reglas de subtareas, progreso, préstamos y rol (#99).
#[tauri::command]
pub async fn cambiar_estado(
    estado: State<'_, AppState>,
    id: String,
    nuevo_estado: EstadoTarea,
) -> Resultado<ResultadoCambioEstado> {
    if nuevo_estado == EstadoTarea::EnRevision {
        exigir_sin_guardados(&estado, &id)?;
    }
    cambiar_estado_en(&estado, &id, nuevo_estado)
}

/// Lo guardado para después no está en la rama: se avisa antes de mandarla a revisión. Si no se puede
/// consultar (sin Unity VC o sin conexión), no se frena.
pub fn exigir_sin_guardados(estado: &AppState, id: &str) -> Resultado<()> {
    if crate::guardados::cuantos(estado, id).unwrap_or(0) > 0 {
        return Err(Error::Validacion(format!(
            "{} tiene cambios guardados sin enviar. Recupéralos y envíalos, o descártalos, antes de mandarla a revisión",
            id.trim()
        )));
    }
    Ok(())
}

/// Lo mismo que [`cambiar_estado`], sin el envoltorio de Tauri (para pruebas en
/// el entorno real).
pub fn cambiar_estado_en(
    estado: &AppState,
    id: &str,
    nuevo_estado: EstadoTarea,
) -> Resultado<ResultadoCambioEstado> {
    con_ops(estado, "cambiar_estado", |c, autor| {
        tareas::cambiar_estado(c, autor, id, nuevo_estado, &ahora_iso())
    })
}

/// `borrar_progreso(id)`: revierte en Unity VC las ramas del subárbol hasta su
/// changeset inicial (descartando cambios pendientes sin check-in) y borra
/// commits/préstamos en SQLite + `ops/` dejando la tarea en `'por hacer'` (#100).
#[tauri::command]
pub async fn borrar_progreso(estado: State<'_, AppState>, id: String) -> Resultado<Vec<Tarea>> {
    borrar_progreso_en(&estado, &id)
}

/// Lo mismo que [`borrar_progreso`], sin el envoltorio de Tauri (para pruebas en
/// el entorno real).
pub fn borrar_progreso_en(estado: &AppState, id: &str) -> Resultado<Vec<Tarea>> {
    let yo = estado.exigir_permiso("borrar_progreso")?;
    let workspace = estado.workspace_abierto()?;
    let repo = estado.repo_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let ramas_a_revertir = estado.con_db(|db| tareas::ramas_por_revertir(db.conexion(), id))?;
    // Revertir descarta lo que haya sin enviar en la carpeta: solo si es de una de estas ramas.
    let pendientes = ramas::cambios_pendientes(estado, &workspace)?;
    if !pendientes.is_empty() {
        let actual = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?.rama;
        if !ramas_a_revertir
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&actual))
        {
            return Err(Error::Validacion(format!(
                "Tienes {} cambio(s) sin enviar en {actual}. Envíalos o descártalos antes de borrar el progreso de {}",
                pendientes.len(),
                id.trim()
            )));
        }
    }
    let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
    for rama in &ramas_a_revertir {
        ramas::revertir_rama_a_base(
            estado,
            &workspace,
            &repo_cm,
            rama,
            &format!("Revertir progreso de {}", id.trim()),
        )?;
    }

    estado.con_db(|db| tareas::borrar_progreso(db.conexion(), &autor, id, &ahora_iso()))
}

/// `reabrir_tarea(id, motivo)`: devuelve una tarea `'terminada'` a `'en revisión'`
/// con motivo obligatorio (máx. 3 veces; luego solo Administrador) y notifica a
/// Líderes y Administradores (`tarea_reabierta`, #100).
#[tauri::command]
pub async fn reabrir_tarea(
    estado: State<'_, AppState>,
    id: String,
    motivo: String,
) -> Resultado<Tarea> {
    reabrir_en(&estado, &id, &motivo)
}

/// Lo mismo que [`reabrir_tarea`], sin el envoltorio de Tauri.
pub fn reabrir_en(estado: &AppState, id: &str, motivo: &str) -> Resultado<Tarea> {
    con_ops(estado, "reabrir_tarea", |c, autor| {
        tareas::reabrir(c, autor, id, motivo, &ahora_iso())
    })
}

/// `aprobar_tarea(id)`: Líder/Admin aprueba una tarea pendiente (`pendiente_aprobacion = false`) (#101).
#[tauri::command]
pub async fn aprobar_tarea(estado: State<'_, AppState>, id: String) -> Resultado<Tarea> {
    aprobar_tarea_en(&estado, &id)
}

/// Lo mismo que [`aprobar_tarea`], sin el envoltorio de Tauri.
pub fn aprobar_tarea_en(estado: &AppState, id: &str) -> Resultado<Tarea> {
    con_ops(estado, "aprobar_tarea", |c, autor| {
        tareas::aprobar_tarea(c, autor, id, &ahora_iso())
    })
}

/// `aprobar_tareas(ids)`: Líder/Admin aprueba varias tareas pendientes a la vez (#101).
#[tauri::command]
pub async fn aprobar_tareas(
    estado: State<'_, AppState>,
    ids: Vec<String>,
) -> Resultado<Vec<Tarea>> {
    aprobar_tareas_en(&estado, &ids)
}

/// Lo mismo que [`aprobar_tareas`], sin el envoltorio de Tauri.
pub fn aprobar_tareas_en(estado: &AppState, ids: &[String]) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "aprobar_tareas", |c, autor| {
        tareas::aprobar_tareas(c, autor, ids, &ahora_iso())
    })
}

/// `editar_y_aprobar_tarea(id, campos)`: Líder/Admin edita y aprueba una tarea pendiente en un solo comando (#101).
#[tauri::command]
pub async fn editar_y_aprobar_tarea(
    estado: State<'_, AppState>,
    id: String,
    campos: CambiosTarea,
) -> Resultado<Tarea> {
    editar_y_aprobar_en(&estado, &id, &campos)
}

/// Lo mismo que [`editar_y_aprobar_tarea`], sin el envoltorio de Tauri.
pub fn editar_y_aprobar_en(estado: &AppState, id: &str, campos: &CambiosTarea) -> Resultado<Tarea> {
    con_ops(estado, "editar_y_aprobar_tarea", |c, autor| {
        tareas::editar_y_aprobar(c, autor, id, campos, &ahora_iso())
    })
}

/// `advertir_tarea_pendiente(id, mensaje)`: Líder/Admin avisa al creador sin aprobarla (#101).
#[tauri::command]
pub async fn advertir_tarea_pendiente(
    estado: State<'_, AppState>,
    id: String,
    mensaje: String,
) -> Resultado<()> {
    advertir_pendiente_en(&estado, &id, &mensaje)
}

/// Lo mismo que [`advertir_tarea_pendiente`], sin el envoltorio de Tauri.
pub fn advertir_pendiente_en(estado: &AppState, id: &str, mensaje: &str) -> Resultado<()> {
    con_ops(estado, "advertir_tarea_pendiente", |c, autor| {
        tareas::advertir_pendiente(c, autor, id, mensaje, &ahora_iso())
    })
}

/// Lista las ediciones pendientes de aprobación (#102).
#[tauri::command]
pub fn listar_ediciones_pendientes(
    estado: State<'_, AppState>,
) -> Resultado<Vec<EdicionPendiente>> {
    listar_ediciones_pendientes_en(&estado)
}

/// Lo mismo que [`listar_ediciones_pendientes`], sin el envoltorio de Tauri.
pub fn listar_ediciones_pendientes_en(estado: &AppState) -> Resultado<Vec<EdicionPendiente>> {
    let _yo = estado.exigir_permiso("listar_ediciones_pendientes")?;
    estado.con_db(|db| tareas::listar_ediciones_pendientes(db.conexion()))
}

/// `proponer_edicion(id, titulo, detalles, motivo?)`: cualquier rol edita título/detalles en `'por hacer'` (#102).
#[tauri::command]
pub async fn proponer_edicion(
    estado: State<'_, AppState>,
    id: String,
    titulo: String,
    detalles: String,
    motivo: Option<String>,
) -> Resultado<ResultadoProponerEdicion> {
    proponer_edicion_en(&estado, &id, &titulo, &detalles, motivo.as_deref())
}

/// Lo mismo que [`proponer_edicion`], sin el envoltorio de Tauri.
pub fn proponer_edicion_en(
    estado: &AppState,
    id: &str,
    titulo: &str,
    detalles: &str,
    motivo: Option<&str>,
) -> Resultado<ResultadoProponerEdicion> {
    con_ops(estado, "proponer_edicion", |c, autor| {
        tareas::proponer_edicion(
            c,
            autor,
            id,
            titulo,
            detalles,
            motivo,
            &ahora_iso(),
            &hoy_local(),
        )
    })
}

/// `aprobar_modificacion(id)`: Líder/Admin confirma la edición pendiente (#102).
#[tauri::command]
pub async fn aprobar_modificacion(estado: State<'_, AppState>, id: String) -> Resultado<Tarea> {
    aprobar_modificacion_en(&estado, &id)
}

/// Lo mismo que [`aprobar_modificacion`], sin el envoltorio de Tauri.
pub fn aprobar_modificacion_en(estado: &AppState, id: &str) -> Resultado<Tarea> {
    con_ops(estado, "aprobar_modificacion", |c, autor| {
        tareas::aprobar_modificacion(c, autor, id, &ahora_iso())
    })
}

/// `aprobar_modificaciones(ids)`: Líder/Admin confirma varias ediciones pendientes a la vez (#102).
#[tauri::command]
pub async fn aprobar_modificaciones(
    estado: State<'_, AppState>,
    ids: Vec<String>,
) -> Resultado<Vec<Tarea>> {
    aprobar_modificaciones_en(&estado, &ids)
}

/// Lo mismo que [`aprobar_modificaciones`], sin el envoltorio de Tauri.
pub fn aprobar_modificaciones_en(estado: &AppState, ids: &[String]) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "aprobar_modificaciones", |c, autor| {
        tareas::aprobar_modificaciones(c, autor, ids, &ahora_iso())
    })
}

/// `rechazar_modificacion(id)`: Líder/Admin rechaza la edición pendiente y restaura los valores anteriores (#102).
#[tauri::command]
pub async fn rechazar_modificacion(estado: State<'_, AppState>, id: String) -> Resultado<Tarea> {
    rechazar_modificacion_en(&estado, &id)
}

/// Lo mismo que [`rechazar_modificacion`], sin el envoltorio de Tauri.
pub fn rechazar_modificacion_en(estado: &AppState, id: &str) -> Resultado<Tarea> {
    con_ops(estado, "rechazar_modificacion", |c, autor| {
        tareas::rechazar_modificacion(c, autor, id, &ahora_iso())
    })
}

/// Tareas en la Papelera ordenadas de la más reciente a la más antigua (#103).
#[tauri::command]
pub fn listar_papelera(estado: State<'_, AppState>) -> Resultado<Vec<Tarea>> {
    listar_papelera_en(&estado)
}

/// Lo mismo que [`listar_papelera`], sin el envoltorio de Tauri.
pub fn listar_papelera_en(estado: &AppState) -> Resultado<Vec<Tarea>> {
    let _yo = estado.exigir_permiso("listar_papelera")?;
    estado.con_db(|db| tareas::listar_papelera(db.conexion()))
}

/// `eliminar_tarea(id, justificacion)`: manda a Papelera con cascada sobre
/// subtareas activas, marca sus ramas en Unity VC y notifica a los creadores (#103).
#[tauri::command]
pub async fn eliminar_tarea(
    estado: State<'_, AppState>,
    id: String,
    justificacion: String,
) -> Resultado<Vec<Tarea>> {
    eliminar_tarea_en(&estado, &id, &justificacion)
}

/// Versión sin envoltorio Tauri de [`eliminar_tarea`] (para pruebas reales).
pub fn eliminar_tarea_en(
    estado: &AppState,
    id: &str,
    justificacion: &str,
) -> Resultado<Vec<Tarea>> {
    let yo = estado.exigir_permiso("eliminar_tarea")?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };
    let afectadas = estado
        .con_db(|db| tareas::eliminar(db.conexion(), &autor, id, justificacion, &ahora_iso()))?;
    if let Ok(repo) = estado.repo_abierto() {
        let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
        for t in &afectadas {
            if let Some(ref rama) = t.rama_asociada {
                let motivo = t
                    .justificacion_eliminacion
                    .as_deref()
                    .unwrap_or(justificacion);
                ramas::marcar_rama_eliminada(estado, &repo_cm, rama, motivo)?;
            }
        }
    }
    Ok(afectadas)
}

/// `restaurar_tarea(id)`: saca de la Papelera una tarea y lo que se eliminó junto con ella.
#[tauri::command]
pub async fn restaurar_tarea(estado: State<'_, AppState>, id: String) -> Resultado<Vec<Tarea>> {
    restaurar_tarea_en(&estado, &id)
}

pub fn restaurar_tarea_en(estado: &AppState, id: &str) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "restaurar_tarea", |c, autor| {
        tareas::restaurar(c, autor, id, &ahora_iso())
    })
}

#[tauri::command]
pub async fn comentar_tarea(
    estado: State<'_, AppState>,
    id: String,
    texto: String,
) -> Resultado<Comentario> {
    comentar_en(&estado, &id, &texto, None)
}

/// `ia`: nombre de la IA que lo escribe por MCP a nombre de la persona.
pub fn comentar_en(
    estado: &AppState,
    id: &str,
    texto: &str,
    ia: Option<&str>,
) -> Resultado<Comentario> {
    con_ops(estado, "comentar_tarea", |c, autor| {
        comentarios::comentar(c, autor.email, id, texto, ia, &ahora_iso())
    })
}

#[tauri::command]
pub fn listar_comentarios(estado: State<'_, AppState>, id: String) -> Resultado<Vec<Comentario>> {
    listar_comentarios_en(&estado, &id)
}

pub fn listar_comentarios_en(estado: &AppState, id: &str) -> Resultado<Vec<Comentario>> {
    con_ops(estado, "listar_comentarios", |c, _| {
        comentarios::de_tarea(c, id)
    })
}

/// `eliminar_definitivamente(id)`: borra de SQLite una tarea en Papelera y sus
/// subtareas en Papelera, e intenta purgar sus ramas en Unity VC de hojas a raíz (#103).
#[tauri::command]
pub async fn eliminar_definitivamente(estado: State<'_, AppState>, id: String) -> Resultado<Purga> {
    eliminar_definitivamente_en(&estado, &id)
}

/// Versión sin envoltorio Tauri de [`eliminar_definitivamente`] (para pruebas reales).
pub fn eliminar_definitivamente_en(estado: &AppState, id: &str) -> Resultado<Purga> {
    let purgadas = con_ops(estado, "eliminar_definitivamente", |c, autor| {
        tareas::eliminar_definitivamente(c, autor, id, &ahora_iso())
    })?;
    Ok(purgar_ramas(estado, purgadas))
}

/// "Eliminar todo" de la Papelera (#333): cada quien borra lo que puede; lo demás se queda.
#[tauri::command]
pub async fn vaciar_papelera(estado: State<'_, AppState>) -> Resultado<Purga> {
    vaciar_papelera_en(&estado)
}

/// Versión sin envoltorio Tauri de [`vaciar_papelera`].
pub fn vaciar_papelera_en(estado: &AppState) -> Resultado<Purga> {
    let purgadas = con_ops(estado, "vaciar_papelera", |c, autor| {
        tareas::vaciar_papelera(c, autor, &ahora_iso())
    })?;
    Ok(purgar_ramas(estado, purgadas))
}

/// Borra las ramas de lo ya purgado, de hojas a raíz.
fn purgar_ramas(estado: &AppState, purgadas: Vec<Tarea>) -> Purga {
    let mut ramas_sin_borrar = Vec::new();
    if let Ok(repo) = estado.repo_abierto() {
        let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
        let workspace = estado.workspace_abierto().ok();
        for t in purgadas.iter().rev() {
            if let Some(ref rama) = t.rama_asociada {
                let borrada =
                    ramas::purgar_rama_definitiva(estado, workspace.as_deref(), &repo_cm, rama);
                if !matches!(borrada, Ok(true)) {
                    ramas_sin_borrar.push(rama.clone());
                }
            }
        }
    }
    Purga {
        tareas: purgadas,
        ramas_sin_borrar,
    }
}

/// Lista los cambios sin check-in del workspace (`cm status`) indicando si el workspace
/// apunta a `rama` (guardia de rama, #105).
// Red o `cm`: corre en un hilo aparte para no congelar la ventana (un comando síncrono de Tauri
// corre en el hilo principal).
#[tauri::command(async)]
pub fn cambios_pendientes(
    estado: State<'_, AppState>,
    rama: Option<String>,
) -> Resultado<PendientesRama> {
    cambios_pendientes_en(&estado, rama.as_deref())
}

/// Versión sin envoltorio Tauri de [`cambios_pendientes`].
#[tauri::command]
pub async fn preparar_descartar_pendientes(
    estado: State<'_, AppState>,
    tarea_id: String,
    ruta: Option<String>,
) -> Resultado<crate::descarte_pendientes::PlanDescarte> {
    crate::descarte_pendientes::preparar_en(&estado, &tarea_id, ruta.as_deref())
}

#[tauri::command]
pub async fn descartar_pendientes(
    estado: State<'_, AppState>,
    plan_id: String,
    confirmacion: String,
) -> Resultado<crate::descarte_pendientes::ResultadoDescarte> {
    crate::descarte_pendientes::descartar_en(&estado, &plan_id, &confirmacion)
}

/// Versión sin envoltorio Tauri de [`cambios_pendientes`].
pub fn cambios_pendientes_en(estado: &AppState, rama: Option<&str>) -> Resultado<PendientesRama> {
    let yo = estado.exigir_permiso("cambios_pendientes")?;
    let carpeta = estado.con_db(|db| Ok(db.carpeta().map(std::path::Path::to_path_buf)))?;
    let observado_en = ahora_iso();
    let workspace = estado.workspace_abierto()?;
    let actual = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?;
    let en_rama_esperada = rama.map_or(true, |r| {
        actual
            .rama
            .eq_ignore_ascii_case(r.trim().trim_end_matches('/'))
    });
    let archivos_detallados = if en_rama_esperada {
        ramas::cambios_pendientes_detallados(estado, &workspace)?
    } else {
        Vec::new()
    };
    let despues = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?;
    if despues.rama != actual.rama
        || estado.workspace_abierto()? != workspace
        || estado.usuario_actual().as_deref() != Some(&yo.email)
    {
        return Err(Error::Validacion(
            "La carpeta cambió durante la consulta. Vuelve a consultar.".into(),
        ));
    }
    let actividad = estado.con_db(|db| {
        if db.carpeta() != carpeta.as_deref() {
            return Err(Error::Validacion(
                "El proyecto cambió durante la consulta de pendientes".into(),
            ));
        }
        if en_rama_esperada {
            crate::actividad_pendiente::registrar(
                db.conexion(),
                &yo.email,
                &actual.rama,
                archivos_detallados.clone(),
                &observado_en,
            )?;
        }
        crate::actividad_pendiente::listar(db.conexion(), &yo.email)
    })?;
    Ok(PendientesRama {
        rama_actual: actual.rama,
        en_rama_esperada,
        archivos: archivos_detallados.iter().map(|a| a.ruta.clone()).collect(),
        archivos_detallados,
        actividad,
    })
}

/// Reportes del equipo recibidos del servidor; también para quien no tiene workspace.
#[tauri::command]
pub fn listar_actividad_pendiente(
    estado: State<'_, AppState>,
) -> Resultado<Vec<crate::actividad_pendiente::ActividadPendiente>> {
    let yo = estado.exigir_permiso("listar_actividad_pendiente")?;
    estado.con_db(|db| crate::actividad_pendiente::listar(db.conexion(), &yo.email))
}

/// Cambia el workspace local hacia la rama asociada de `id` si no hay cambios sin check-in (#105).
#[tauri::command]
pub async fn cambiar_a_rama_tarea(estado: State<'_, AppState>, id: String) -> Resultado<String> {
    cambiar_a_rama_tarea_en(&estado, &id)
}

/// Versión sin envoltorio Tauri de [`cambiar_a_rama_tarea`].
pub fn cambiar_a_rama_tarea_en(estado: &AppState, id: &str) -> Resultado<String> {
    let _yo = estado.exigir_permiso("cambiar_a_rama_tarea")?;
    let workspace = estado.workspace_abierto()?;
    let rama = estado.con_db(|db| tareas::rama_para_cambiar(db.conexion(), id))?;
    let pendientes = ramas::cambios_pendientes(estado, &workspace)?;
    if !pendientes.is_empty() {
        return Err(Error::CambiosSinEnviar(pendientes.len()));
    }
    ramas::cambiar_a_rama(estado, &workspace, &rama)?;
    Ok(rama)
}

/// `llevar_cambios_a_tarea(id)`: cambia la carpeta a la rama de `id` llevándose los cambios sin enviar.
#[tauri::command]
pub async fn llevar_cambios_a_tarea(estado: State<'_, AppState>, id: String) -> Resultado<String> {
    llevar_cambios_a_tarea_en(&estado, &id)
}

/// Versión sin envoltorio Tauri de [`llevar_cambios_a_tarea`].
pub fn llevar_cambios_a_tarea_en(estado: &AppState, id: &str) -> Resultado<String> {
    let yo = estado.exigir_permiso("llevar_cambios_a_tarea")?;
    let workspace = estado.workspace_abierto()?;
    let rama = estado.con_db(|db| {
        let rama = tareas::rama_para_cambiar(db.conexion(), id)?;
        let tarea = crate::db::tareas::obtener(db.conexion(), id.trim())?;
        let mia = tarea.asignado_a.as_deref().is_some_and(|d| {
            crate::modelo::normalizar_email(d) == crate::modelo::normalizar_email(&yo.email)
        });
        if !mia && !yo.rol.es_lider_o_admin() {
            return Err(Error::SinPermiso);
        }
        // En una rama con subtareas no se envían cambios: allí quedarían atascados.
        if crate::db::tareas::hijas(db.conexion(), &tarea.id)?
            .iter()
            .any(|h| !h.eliminada)
        {
            return Err(Error::Validacion(format!(
                "{} tiene subtareas: allí no se envían cambios. Llévalos a una de sus subtareas",
                tarea.id
            )));
        }
        Ok(rama)
    })?;
    ramas::cambiar_a_rama_llevando_cambios(estado, &workspace, &rama)?;
    Ok(rama)
}

/// Cambios guardados para después de la propia cuenta (shelves de BranchBoard).
#[tauri::command]
pub async fn cambios_guardados(
    estado: State<'_, AppState>,
) -> Resultado<Vec<crate::guardados::CambiosGuardados>> {
    crate::guardados::listar_en(&estado)
}

/// Guarda para después los cambios sin enviar de la rama de `tarea_id` y deja limpia la carpeta.
#[tauri::command]
pub async fn guardar_cambios(
    estado: State<'_, AppState>,
    tarea_id: String,
) -> Resultado<crate::guardados::CambiosGuardados> {
    crate::guardados::guardar_en(&estado, &tarea_id)
}

/// Vuelve a poner en la carpeta los cambios guardados `shelve` de `tarea_id`, en su rama.
#[tauri::command]
pub async fn recuperar_cambios(
    estado: State<'_, AppState>,
    tarea_id: String,
    shelve: i64,
) -> Resultado<String> {
    crate::guardados::recuperar_en(&estado, &tarea_id, shelve)
}

/// Borra los cambios guardados `shelve` de `tarea_id` sin recuperarlos.
#[tauri::command]
pub async fn descartar_guardados(
    estado: State<'_, AppState>,
    tarea_id: String,
    shelve: i64,
) -> Resultado<()> {
    crate::guardados::descartar_en(&estado, &tarea_id, shelve)
}

/// `hacer_checkin(rama, titulo, descripcion, tipo)`: ejecuta `cm checkin` en la rama
/// de una tarea sin subtareas (con guardia de rama actual y responsable) y guarda el
/// commit con `tipo` en SQLite + `ops/` (#105).
#[tauri::command]
pub async fn hacer_checkin(
    estado: State<'_, AppState>,
    rama: String,
    titulo: String,
    descripcion: String,
    tipo: TipoTarea,
) -> Resultado<Commit> {
    hacer_checkin_en(&estado, &rama, &titulo, &descripcion, tipo)
}

/// Versión sin envoltorio Tauri de [`hacer_checkin`].
pub fn hacer_checkin_en(
    estado: &AppState,
    rama: &str,
    titulo: &str,
    descripcion: &str,
    tipo: TipoTarea,
) -> Resultado<Commit> {
    let yo = estado.exigir_permiso("hacer_checkin")?;
    let _mutacion = estado
        .iniciar_cambio_workspace()
        .ok_or_else(|| Error::Validacion("Ya hay una operación de cambios en curso".into()))?;
    let workspace = estado.workspace_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let tarea = estado.con_db(|db| tareas::tarea_para_checkin(db.conexion(), &yo.email, rama))?;
    let rama_tarea = tarea
        .rama_asociada
        .as_deref()
        .ok_or_else(|| Error::Validacion("La tarea no tiene rama asociada".into()))?;
    let comentario = tareas::armar_comentario_checkin(titulo, descripcion, tipo)?;

    let cs = ramas::hacer_checkin_workspace(estado, &workspace, rama_tarea, &comentario)?;
    let diffs_checkin = if let Ok(repo) = estado.repo_abierto() {
        let hay_prestamos = estado
            .con_db(|db| {
                Ok(!crate::db::commits::prestamos_vigentes(db.conexion(), &tarea.id)?.is_empty())
            })
            .unwrap_or(false);
        if hay_prestamos {
            let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
            ramas::archivos_changeset(estado, Some(&workspace), &repo_cm, cs).unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    estado.con_db(|db| {
        let commit = tareas::registrar_checkin(
            db.conexion(),
            &autor,
            &DatosCheckin {
                tarea_id: &tarea.id,
                changeset: cs,
                titulo,
                descripcion,
                tipo,
            },
            &ahora_iso(),
            &ahora_local_segundo(),
        )?;
        if !diffs_checkin.is_empty() {
            tareas::actualizar_tocados_de_prestamos(
                db.conexion(),
                &tarea.id,
                Some(&[]),
                &[(cs, diffs_checkin)],
            )?;
        }
        Ok(commit)
    })
}

/// `crear_rama_desde_espera(espera_id, titulo, detalles, tipo)`: convierte una
/// subtarea `"En espera"` en subtarea normal, crea su rama desde la cabeza del padre
/// y mueve el workspace + los cambios pendientes hacia ella con `cm switch --noinput` (#106).
#[tauri::command]
pub async fn crear_rama_desde_espera(
    estado: State<'_, AppState>,
    espera_id: String,
    titulo: String,
    detalles: String,
    tipo: TipoTarea,
) -> Resultado<Tarea> {
    crear_rama_desde_espera_en(&estado, &espera_id, &titulo, &detalles, tipo)
}

/// Versión sin envoltorio Tauri de [`crear_rama_desde_espera`].
pub fn crear_rama_desde_espera_en(
    estado: &AppState,
    espera_id: &str,
    titulo: &str,
    detalles: &str,
    tipo: TipoTarea,
) -> Resultado<Tarea> {
    let yo = estado.exigir_permiso("crear_rama_desde_espera")?;
    let workspace = estado.workspace_abierto()?;
    let repo = estado.repo_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let (espera, rama_padre, asignado) = estado.con_db(|db| {
        tareas::preparar_rama_desde_espera(
            db.conexion(),
            &yo.email,
            yo.rol,
            espera_id,
            titulo,
            tipo,
        )
    })?;

    let actual = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?;
    if !actual.rama.eq_ignore_ascii_case(&rama_padre) {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto está en la rama {}, pero los cambios en espera son de la rama {rama_padre} — cambia de rama antes de continuar",
            actual.rama
        )));
    }

    // La rama hija nace de la cabeza del padre: se comprueba antes de crearla, para no dejarla suelta.
    ramas::comprobar_que_se_pueden_llevar(estado, &workspace, &rama_padre)?;

    let cliente = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?;
    let rama_hija = ramas::crear_rama_tarea(
        &cliente,
        &repo.repo,
        Some(&rama_padre),
        &espera.id,
        titulo.trim(),
    )?;

    ramas::cambiar_a_rama_llevando_cambios(estado, &workspace, &rama_hija.name)?;

    estado.con_db(|db| {
        tareas::convertir_espera_en_subtarea(
            db.conexion(),
            &autor,
            &DatosRamaDesdeEspera {
                espera_id: &espera.id,
                titulo,
                detalles,
                tipo,
                asignado_a: &asignado,
                rama: &rama_hija.name,
                ultimo_changeset_visto: rama_hija.head_changeset,
            },
            &ahora_iso(),
        )
    })
}

/// Crea una subtarea de `padre_id` con su rama y le pasa los cambios sin enviar del padre, en un solo
/// paso (servidor MCP, #315). Por dentro es la "En espera" de siempre: se usa la que haya o se crea una.
/// Devuelve la subtarea y los archivos que se fueron con ella.
pub fn crear_subtarea_con_cambios_en(
    estado: &AppState,
    padre_id: &str,
    titulo: &str,
    detalles: &str,
    tipo: TipoTarea,
) -> Resultado<(Tarea, Vec<String>)> {
    let yo = estado.exigir_permiso("crear_rama_desde_espera")?;
    if titulo.trim().is_empty() {
        return Err(Error::Validacion(
            "El título de la subtarea es obligatorio".into(),
        ));
    }
    let workspace = estado.workspace_abierto()?;
    let (padre, espera) = estado.con_db(|db| {
        let padre = crate::db::tareas::obtener(db.conexion(), padre_id.trim())?;
        let espera = crate::db::tareas::hijas(db.conexion(), &padre.id)?
            .into_iter()
            .find(|h| !h.eliminada && h.tipo == TipoTarea::SinDefinir);
        Ok((padre, espera))
    })?;
    let es_de_otro = padre.asignado_a.as_deref().is_some_and(|d| {
        crate::modelo::normalizar_email(d) != crate::modelo::normalizar_email(&yo.email)
    });
    if es_de_otro && !yo.rol.es_lider_o_admin() {
        return Err(Error::SinPermiso);
    }
    let rama_padre = padre
        .rama_asociada
        .clone()
        .ok_or_else(|| Error::Validacion(format!("La tarea {} todavía no tiene rama", padre.id)))?;
    let en_la_del_padre = || -> Resultado<bool> {
        let actual = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?;
        Ok(actual.rama.eq_ignore_ascii_case(&rama_padre))
    };
    if !en_la_del_padre()? {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto no está en la rama de {}. Cambia a esa rama antes de mover sus cambios",
            padre.id
        )));
    }
    let cambios = ramas::cambios_pendientes(estado, &workspace)?;
    if cambios.is_empty() {
        return Err(Error::Validacion(format!(
            "No hay cambios sin enviar en la rama de {}. Si los hiciste en Unity, guarda la escena primero",
            padre.id
        )));
    }

    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };
    let ya_estaba = espera.is_some();
    let espera = match espera {
        Some(e) => e,
        None => estado.con_db(|db| {
            tareas::crear_en_espera(
                db.conexion(),
                &autor,
                &padre.id,
                cambios.len(),
                &ahora_iso(),
                &hoy_local(),
            )
        })?,
    };
    match crear_rama_desde_espera_en(estado, &espera.id, titulo, detalles, tipo) {
        Ok(t) => Ok((t, cambios)),
        Err(e) => {
            // Si los cambios siguen en el padre, no se deja una "En espera" que nadie pidió.
            if !ya_estaba && en_la_del_padre().unwrap_or(false) {
                let _ = estado.con_db(|db| {
                    tareas::quitar_en_espera(db.conexion(), &autor, &espera.id, &ahora_iso())
                });
            }
            Err(e)
        }
    }
}

/// Lista los cambios prestados de `tarea_id`, o todos los del proyecto si es `None` (#108).
#[tauri::command]
pub fn listar_cambios_prestados(
    estado: State<'_, AppState>,
    tarea_id: Option<String>,
) -> Resultado<Vec<CambioPrestado>> {
    listar_cambios_prestados_en(&estado, tarea_id.as_deref())
}

/// Versión sin envoltorio Tauri de [`listar_cambios_prestados`].
pub fn listar_cambios_prestados_en(
    estado: &AppState,
    tarea_id: Option<&str>,
) -> Resultado<Vec<CambioPrestado>> {
    let _yo = estado.exigir_permiso("listar_cambios_prestados")?;
    estado.con_db(|db| tareas::listar_cambios_prestados(db.conexion(), tarea_id))
}

/// `traer_cambios(destino_id, origen_id, hash?)`: trae trabajo prestado desde `origen_id`
/// (`None` = todos sus commits, `Some(cs)` = puntual) mediante `cm merge --cherrypicking`,
/// guarda el changeset del merge y los archivos que llegaron y lo publica en `ops/` (#108).
#[tauri::command]
pub async fn traer_cambios(
    estado: State<'_, AppState>,
    destino_id: String,
    origen_id: String,
    hash: Option<String>,
) -> Resultado<CambioPrestado> {
    traer_cambios_en(&estado, &destino_id, &origen_id, hash.as_deref())
}

/// Versión sin envoltorio Tauri de [`traer_cambios`].
pub fn traer_cambios_en(
    estado: &AppState,
    destino_id: &str,
    origen_id: &str,
    hash: Option<&str>,
) -> Resultado<CambioPrestado> {
    let yo = estado.exigir_permiso("traer_cambios")?;
    let workspace = estado.workspace_abierto()?;
    let repo = estado.repo_abierto()?;
    let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let (info, cs_puntual) = estado.con_db(|db| {
        tareas::preparar_traer_cambios(db.conexion(), &autor, destino_id, origen_id, hash)
    })?;

    let comentario = match cs_puntual {
        Some(cs) => format!(
            "Préstamo de {} (cs:{cs}) hacia {}",
            info.origen_id, info.destino_id
        ),
        None => format!(
            "Préstamo de {} (todos) hacia {}",
            info.origen_id, info.destino_id
        ),
    };
    let resultado = ramas::traer_cambios_workspace(
        estado,
        &workspace,
        &repo_cm,
        &info.rama_destino,
        &info.rama_origen,
        cs_puntual,
        &comentario,
    )?;

    let hash_str = cs_puntual.map(|n| n.to_string());
    estado.con_db(|db| {
        tareas::registrar_traer_cambios(
            db.conexion(),
            &autor,
            &DatosTraerCambios {
                destino_id: &info.destino_id,
                origen_id: &info.origen_id,
                hash: hash_str.as_deref(),
                changeset_merge: resultado.changeset,
                archivos: resultado.archivos,
            },
            &ahora_iso(),
        )
    })
}

/// `devolver_cambios_prestados(prestamo_id)`: ejecuta un merge sustractivo en Unity VC
/// sobre el `changeset_merge` guardado y marca el préstamo como devuelto (conservándolo
/// como historial en `cambios_prestados`, #108).
#[tauri::command]
pub async fn devolver_cambios_prestados(
    estado: State<'_, AppState>,
    prestamo_id: String,
) -> Resultado<CambioPrestado> {
    devolver_cambios_prestados_en(&estado, &prestamo_id)
}

/// Versión sin envoltorio Tauri de [`devolver_cambios_prestados`].
pub fn devolver_cambios_prestados_en(
    estado: &AppState,
    prestamo_id: &str,
) -> Resultado<CambioPrestado> {
    let yo = estado.exigir_permiso("devolver_cambios_prestados")?;
    let workspace = estado.workspace_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let (prestamo, rama_destino, cs_merge) = estado
        .con_db(|db| tareas::preparar_devolver_cambios(db.conexion(), &autor, prestamo_id))?;

    let comentario = format!(
        "Devuelve préstamo {} de {} (cs:{cs_merge})",
        prestamo.id, prestamo.origen_id
    );
    ramas::devolver_cambios_workspace(estado, &workspace, &rama_destino, cs_merge, &comentario)?;

    estado.con_db(|db| {
        tareas::registrar_devolver_cambios(db.conexion(), &autor, &prestamo.id, &ahora_iso())
    })
}

/// `eliminar_cambios_ajenos(prestamo_id)`: restaura los archivos prestados modificados
/// a la revisión que llegó en `changeset_merge`, crea un check-in automático si modificó
/// el workspace respecto a la cabeza y publica `eliminar_cambios_ajenos` en `ops/` (#109).
#[tauri::command]
pub async fn eliminar_cambios_ajenos(
    estado: State<'_, AppState>,
    prestamo_id: String,
) -> Resultado<CambioPrestado> {
    eliminar_cambios_ajenos_en(&estado, &prestamo_id)
}

/// Versión sin envoltorio Tauri de [`eliminar_cambios_ajenos`].
pub fn eliminar_cambios_ajenos_en(
    estado: &AppState,
    prestamo_id: &str,
) -> Resultado<CambioPrestado> {
    let yo = estado.exigir_permiso("eliminar_cambios_ajenos")?;
    let workspace = estado.workspace_abierto()?;
    let repo = estado.repo_abierto()?;
    let repo_cm = format!("{}@{}@unity", repo.repo, repo.org);
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let (prestamo, rama_destino, cs_merge) = estado.con_db(|db| {
        tareas::preparar_eliminar_cambios_ajenos(db.conexion(), &autor, prestamo_id)
    })?;

    let comentario = format!(
        "Se eliminaron cambios ajenos (prestados de {})",
        prestamo.origen_id
    );
    let cs_limpio = ramas::eliminar_cambios_ajenos_workspace(
        estado,
        &workspace,
        &repo_cm,
        &rama_destino,
        cs_merge,
        &prestamo.archivos_tocados,
        &comentario,
    )?;

    estado.con_db(|db| {
        tareas::registrar_eliminar_cambios_ajenos(
            db.conexion(),
            &autor,
            &prestamo.id,
            cs_limpio,
            &ahora_iso(),
        )
    })
}

struct CheckinsRemotos<'a> {
    estado: &'a AppState,
    cliente: &'a crate::servidor::ClienteServidor,
    repo: &'a str,
    repo_cm: String,
    usuario: &'a str,
}

impl CheckinsRemotos<'_> {
    fn validar_contexto(&self) -> Resultado<()> {
        let actual = self.estado.repo_abierto()?;
        if self.estado.usuario_actual().as_deref() != Some(self.usuario)
            || format!("{}@{}@unity", actual.repo, actual.org) != self.repo_cm
        {
            return Err(Error::Validacion(
                "El proyecto o la cuenta cambió. Vuelve a abrir la tarea.".into(),
            ));
        }
        Ok(())
    }
}

impl crate::eliminacion_checkins::RepositorioCheckins for CheckinsRemotos<'_> {
    fn listar(&self, rama: &str) -> Resultado<Vec<crate::servidor::Changeset>> {
        self.validar_contexto()?;
        self.cliente
            .changesets_de_rama(self.repo, rama)?
            .ok_or_else(|| Error::Validacion("La rama ya no existe en Unity".into()))
    }

    fn comprobar_borrable(&self, rama: &str, changeset: i64) -> Resultado<()> {
        self.validar_contexto()?;
        if let Ok(workspace) = self.estado.workspace_abierto() {
            let actual = crate::cm::lectura::rama_actual_workspace(self.estado, &workspace)?;
            if actual.rama.eq_ignore_ascii_case(rama) {
                return Err(Error::Validacion("Cambia tu carpeta del proyecto a otra rama antes de eliminar este envío. No se cambiarán ni descartarán tus archivos automáticamente.".into()));
            }
        }
        let enlaces = crate::cm::Comando::cm()
            .args(["find", "merge"])
            .arg(format!(
                "where srcbranch='br:{rama}' on repository '{}'",
                self.repo_cm
            ))
            .args(["--format={srcchangeset}", "--nototal"])
            .exigir_exito(self.estado)?;
        if enlaces
            .lines()
            .filter_map(|l| l.trim().parse::<i64>().ok())
            .any(|cs| cs == changeset)
        {
            return Err(Error::Validacion("Este envío ya se llevó a otra rama y Unity no permite borrarlo del historial. Sus cambios deben deshacerse conservando el historial.".into()));
        }
        Ok(())
    }

    fn eliminar(&self, changeset: i64) -> Resultado<()> {
        self.validar_contexto()?;
        crate::cm::Comando::cm()
            .args(["changeset", "delete"])
            .arg(format!("cs:{changeset}@{}", self.repo_cm))
            .exigir_exito(self.estado)?;
        Ok(())
    }
}

fn con_checkins_remotos<T>(
    estado: &AppState,
    comando: &str,
    f: impl FnOnce(&rusqlite::Connection, &AutorTarea<'_>, &CheckinsRemotos<'_>) -> Resultado<T>,
) -> Resultado<T> {
    let yo = estado.exigir_permiso(comando)?;
    let carpeta = estado.con_db(|db| Ok(db.carpeta().map(std::path::Path::to_path_buf)))?;
    let repo = estado.repo_abierto()?;
    let cliente = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?;
    let fuente = CheckinsRemotos {
        estado,
        cliente: &cliente,
        repo: &repo.repo,
        repo_cm: format!("{}@{}@unity", repo.repo, repo.org),
        usuario: &yo.email,
    };
    // Mantiene la base original durante la operación; no escribe en otro proyecto si se cambia la vista.
    estado.con_db(|db| {
        if db.carpeta() != carpeta.as_deref() {
            return Err(Error::Validacion(
                "El proyecto cambió. Vuelve a abrir la tarea.".into(),
            ));
        }
        fuente.validar_contexto()?;
        let actual = crate::identidad::permisos::usuario_actual(db.conexion(), &yo.email)?;
        crate::identidad::permisos::exigir(comando, &actual)?;
        f(
            db.conexion(),
            &AutorTarea {
                email: &actual.email,
                rol: actual.rol,
            },
            &fuente,
        )
    })
}

#[tauri::command]
pub async fn preparar_eliminar_checkin(
    estado: State<'_, AppState>,
    tarea_id: String,
    hash: String,
) -> Resultado<crate::eliminacion_checkins::PlanEliminarCheckin> {
    con_checkins_remotos(&estado, "preparar_eliminar_checkin", |c, yo, repo| {
        crate::eliminacion_checkins::preparar(c, yo.email, yo.rol, &tarea_id, &hash, repo)
    })
}

#[tauri::command]
pub async fn eliminar_checkin(
    estado: State<'_, AppState>,
    tarea_id: String,
    hash: String,
    confirmacion: String,
) -> Resultado<Vec<Commit>> {
    let _mutacion = estado
        .iniciar_cambio_workspace()
        .ok_or_else(|| Error::Validacion("Ya hay una operación de cambios en curso".into()))?;
    // Evita que un polling iniciado antes del borrado vuelva a insertar su snapshot anterior.
    let _polling = estado.iniciar_polling().ok_or_else(|| {
        Error::Validacion(
            "Hay una actualización de Unity en curso. Inténtalo de nuevo en unos segundos.".into(),
        )
    })?;
    let _operacion = estado.iniciar_operacion();
    con_checkins_remotos(&estado, "eliminar_checkin", |c, yo, repo| {
        crate::eliminacion_checkins::eliminar(
            c,
            yo.email,
            yo.rol,
            &tarea_id,
            &hash,
            &confirmacion,
            repo,
        )
    })
}

/// Lista los check-ins cacheados en SQLite de una tarea o de todo el proyecto (#112).
#[tauri::command]
pub fn listar_commits(
    estado: State<'_, AppState>,
    tarea_id: Option<String>,
) -> Resultado<Vec<Commit>> {
    listar_commits_en(&estado, tarea_id.as_deref())
}

/// Versión sin envoltorio Tauri de [`listar_commits`].
pub fn listar_commits_en(estado: &AppState, tarea_id: Option<&str>) -> Resultado<Vec<Commit>> {
    estado.exigir_permiso("listar_commits")?;
    estado.con_db(
        |db| match tarea_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => crate::db::commits::de_tarea(db.conexion(), id),
            None => crate::db::commits::listar_todos(db.conexion()),
        },
    )
}

/// Versión sin envoltorio Tauri que cambia de rama/changeset y ubica Unity sin abrir GUI (#112).
pub fn abrir_en_unity_preparar_en(
    estado: &AppState,
    tarea_id: &str,
    rama: &str,
    changeset: Option<&str>,
) -> Resultado<ResultadoAbrirUnity> {
    let _yo = estado.exigir_permiso("abrir_en_unity")?;
    let workspace = estado.workspace_abierto()?;
    let (lanzador, estado_ws) = estado
        .con_db(|db| unity::preparar_apertura(estado, db, &workspace, tarea_id, rama, changeset))?;
    Ok(ResultadoAbrirUnity {
        rama_actual: estado_ws.rama,
        changeset: estado_ws.changeset,
        ejecutable: lanzador.ejecutable.to_string_lossy().to_string(),
        usa_hub: lanzador.es_hub,
        ya_abierto: false,
    })
}

/// Versión sin envoltorio Tauri completa de [`abrir_en_unity`] (#112). Unity no abre dos veces la misma
/// carpeta: si ya la tiene abierta, la rama cambia en ese mismo Unity y no se lanza otro.
pub fn abrir_en_unity_en(
    estado: &AppState,
    tarea_id: &str,
    rama: &str,
    changeset: Option<&str>,
) -> Resultado<ResultadoAbrirUnity> {
    let _yo = estado.exigir_permiso("abrir_en_unity")?;
    let workspace = estado.workspace_abierto()?;
    let ya_abierto = unity::unity_abierto(&workspace);
    let (lanzador, estado_ws) = estado
        .con_db(|db| unity::preparar_apertura(estado, db, &workspace, tarea_id, rama, changeset))?;
    if !ya_abierto {
        unity::lanzar_unity(&lanzador, &workspace)?;
    }
    Ok(ResultadoAbrirUnity {
        rama_actual: estado_ws.rama,
        changeset: estado_ws.changeset,
        ejecutable: lanzador.ejecutable.to_string_lossy().to_string(),
        usa_hub: lanzador.es_hub,
        ya_abierto,
    })
}

/// Cambia el workspace a la rama/changeset de la tarea y abre Unity Editor o Unity Hub (#112).
#[tauri::command]
pub async fn abrir_en_unity(
    estado: State<'_, AppState>,
    tarea_id: String,
    rama: String,
    changeset: Option<String>,
) -> Resultado<ResultadoAbrirUnity> {
    abrir_en_unity_en(&estado, &tarea_id, &rama, changeset.as_deref())
}

/// Respuesta de `abrir_resolucion_conflicto` (#207).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ResultadoResolucionConflicto {
    /// Rama en la que quedó el workspace (la destino del merge).
    pub rama_actual: String,
    pub workspace: String,
}

/// Deja el workspace de quien autoriza en la rama `destino` del merge que chocó
/// (#207), sin abrir nada. Si ya está ahí no toca nada; si no, exige que no haya
/// cambios sin check-in (un `cm switch` con cambios se queda preguntando) y
/// cambia con `cm switch`. Solo acepta `/main/dev` o ramas debajo.
pub fn preparar_resolucion_conflicto_en(
    estado: &AppState,
    destino: &str,
) -> Resultado<ResultadoResolucionConflicto> {
    let _yo = estado.exigir_permiso("abrir_resolucion_conflicto")?;
    let workspace = estado.workspace_abierto()?;
    let destino = destino.trim().trim_end_matches('/');
    let bajo_dev =
        destino == ramas::RAMA_DEV || destino.starts_with(&format!("{}/", ramas::RAMA_DEV));
    if !bajo_dev {
        return Err(Error::Validacion(format!(
            "La rama destino no es válida: {destino}"
        )));
    }
    let actual = crate::cm::lectura::rama_actual_workspace(estado, &workspace)?;
    let rama_actual = if actual.rama.eq_ignore_ascii_case(destino) {
        actual.rama
    } else {
        let pendientes = ramas::cambios_pendientes(estado, &workspace)?;
        if !pendientes.is_empty() {
            return Err(Error::Validacion(format!(
                "Tienes {} cambio(s) sin enviar en {}. Envíalos o deshazlos antes de resolver el conflicto en {destino}",
                pendientes.len(),
                actual.rama
            )));
        }
        ramas::cambiar_a_rama(estado, &workspace, destino)?.rama
    };
    Ok(ResultadoResolucionConflicto {
        rama_actual,
        workspace: workspace.to_string_lossy().to_string(),
    })
}

/// `abrir_resolucion_conflicto(destino)`: botón "Resolver en Unity VC" de la
/// alerta de conflicto (#207). Deja el workspace en la rama destino
/// ([`preparar_resolucion_conflicto_en`]) y abre Unity VC en su Branch Explorer,
/// donde la persona hace "Merge from this branch" desde la rama origen, resuelve
/// y hace check-in. Después, en una subtarea la escucha de Unity VC cierra la
/// tarea sola (#104); en una tarea general se vuelve a "Autorizar" (#107).
#[tauri::command]
pub async fn abrir_resolucion_conflicto(
    estado: State<'_, AppState>,
    destino: String,
) -> Resultado<ResultadoResolucionConflicto> {
    let resultado = preparar_resolucion_conflicto_en(&estado, &destino)?;
    crate::cm::sesion::abrir_plastic_en_workspace(std::path::Path::new(&resultado.workspace))?;
    Ok(resultado)
}

/// `asignar_revision(id, email)`: elige el revisor de una tarea en revisión (#107).
/// Líder/Admin mientras no tenga revisor; solo el Administrador si ya tiene.
#[tauri::command]
pub async fn asignar_revision(
    estado: State<'_, AppState>,
    id: String,
    email: String,
) -> Resultado<Tarea> {
    asignar_revision_en(&estado, &id, &email)
}

/// Lo mismo que [`asignar_revision`], sin el envoltorio de Tauri.
pub fn asignar_revision_en(estado: &AppState, id: &str, email: &str) -> Resultado<Tarea> {
    con_ops(estado, "asignar_revision", |c, autor| {
        tareas::asignar_revision(c, autor, id, email, &ahora_iso())
    })
}

/// `autorizar_merge(id)`: merge del lado del servidor (API REST, `mergeto`) de la
/// rama de la tarea hacia `/main/dev` (tarea general) o hacia la rama de su tarea
/// padre (subtarea), sin tocar el workspace de quien autoriza (#107).
///
/// Primero valida en SQLite (revisión, subtareas terminadas, sin préstamos), después
/// pide el reporte (`mergeto/report`): si hay archivos en conflicto no se intenta el
/// merge y la tarea no cambia (`conflicto` en la respuesta). Si el servidor lo
/// hace (`OK`, o `MergeNotNeeded` porque ya se conectó a mano), la tarea pasa a
/// `terminada` y el evento `autorizar_merge` viaja por `ops/`.
#[tauri::command]
pub async fn autorizar_merge(
    estado: State<'_, AppState>,
    id: String,
) -> Resultado<ResultadoAutorizacion> {
    autorizar_merge_en(&estado, &id)
}

/// Lo mismo que [`autorizar_merge`], sin el envoltorio de Tauri (para pruebas en
/// el entorno real).
pub fn autorizar_merge_en(estado: &AppState, id: &str) -> Resultado<ResultadoAutorizacion> {
    let yo = estado.exigir_permiso("autorizar_merge")?;
    let repo = estado.repo_abierto()?;
    let autor = AutorTarea {
        email: &yo.email,
        rol: yo.rol,
    };

    let plan = estado.con_db(|db| tareas::plan_de_autorizacion(db.conexion(), &autor, id))?;

    let _guarda = estado.iniciar_operacion();
    let cliente = conectar(estado, &LlaveroSistema, &yo.email, &repo.org)?;
    let reporte = cliente.reporte_merge(&repo.repo, &plan.origen, &plan.destino)?;
    let archivos = reporte.archivos_en_conflicto();
    if !archivos.is_empty() {
        return Ok(ResultadoAutorizacion {
            tareas: estado.con_db(|db| tareas::listar(db.conexion()))?,
            conflicto: Some(ConflictoMerge {
                origen: plan.origen,
                destino: plan.destino,
                archivos,
                mensaje: "No se pueden unir estos archivos automáticamente. Resuélvelo en Unity VC (Merge from) y vuelve a autorizar, o rechaza la revisión para que lo corrija el responsable".into(),
            }),
        });
    }

    let changeset = if reporte.nada_que_mergear() {
        None
    } else {
        let comentario = format!(
            "{}: {} (merge autorizado desde BranchBoard)",
            plan.tarea.id, plan.tarea.titulo
        );
        let resultado = cliente.merge_a(&repo.repo, &plan.origen, &plan.destino, &comentario)?;
        if resultado.hubo_conflicto() {
            return Ok(ResultadoAutorizacion {
                tareas: estado.con_db(|db| tareas::listar(db.conexion()))?,
                conflicto: Some(ConflictoMerge {
                    origen: plan.origen,
                    destino: plan.destino,
                    archivos: Vec::new(),
                    mensaje: resultado.message.unwrap_or_else(|| {
                        "El servidor de Unity VC no pudo unir los cambios por conflictos".into()
                    }),
                }),
            });
        }
        if resultado.nada_que_mergear() {
            None
        } else if resultado.fue_ok() {
            Some(resultado.changeset_number)
        } else {
            return Err(Error::ServidorUnityVc(format!(
                "La unión respondió '{}'",
                resultado.status
            )));
        }
    };

    let tareas = estado.con_db(|db| {
        tareas::registrar_merge_autorizado(
            db.conexion(),
            &autor,
            id,
            &plan.destino,
            changeset,
            &ahora_iso(),
        )
    })?;
    Ok(ResultadoAutorizacion {
        tareas,
        conflicto: None,
    })
}

/// `rechazar_revision(id, motivo)`: la tarea y sus subtareas vuelven a producción,
/// queda `motivo_rechazo` y se notifica al responsable (#107).
#[tauri::command]
pub async fn rechazar_revision(
    estado: State<'_, AppState>,
    id: String,
    motivo: String,
) -> Resultado<Vec<Tarea>> {
    rechazar_revision_en(&estado, &id, &motivo)
}

/// Lo mismo que [`rechazar_revision`], sin el envoltorio de Tauri.
pub fn rechazar_revision_en(estado: &AppState, id: &str, motivo: &str) -> Resultado<Vec<Tarea>> {
    con_ops(estado, "rechazar_revision", |c, autor| {
        tareas::rechazar_revision(c, autor, id, motivo, &ahora_iso())
    })
}
