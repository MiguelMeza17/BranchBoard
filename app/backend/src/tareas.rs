//! Creación, edición y listado de tareas (issue #95). Ver "Modelo de datos:
//! tabla `tareas`", "Notificaciones" (punto 1) y "Sincronización entre
//! máquinas" en `documentacion/BACKEND.md`.
//!
//! Cada cambio que muta `tareas` sale como evento a `ops/` (`crear_tarea`,
//! `crear_tarea_con_subtareas`, `editar_tarea`) con `eventos::publicar`, que lo
//! aplica en la misma transacción local, y las demás máquinas lo reproducen con
//! [`aplicar_evento`] al sincronizar.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Deserializer, Serialize};

use crate::db::commits;
use crate::db::ediciones;
use crate::db::notificaciones::Notificacion;
use crate::db::tareas::{self as db_tareas, Tarea};
use crate::db::usuarios;
use crate::error::{Error, Resultado};
use crate::eventos::{self, Evento};
use crate::modelo::{normalizar_email, EstadoTarea, Rol, TipoNotificacion, TipoTarea};
use crate::notificaciones::{emitir_a_roles_si_falta, emitir_si_falta};
use crate::ramas::TareaDeCadena;
use crate::servidor::Rama;

/// Tipos de evento que maneja este módulo.
pub const TIPOS: &[&str] = &[
    "crear_tarea",
    "crear_tarea_con_subtareas",
    "editar_tarea",
    "mover_tarea",
    "tomar_tarea",
    "asignar_tarea",
    "desasignar_tarea",
    "cambiar_estado",
    "borrar_progreso",
    "reabrir_tarea",
    "aprobar_tarea",
    "aprobar_tareas",
    "editar_y_aprobar_tarea",
    "advertir_tarea_pendiente",
    "proponer_edicion",
    "aprobar_modificacion",
    "aprobar_modificaciones",
    "rechazar_modificacion",
    "eliminar_tarea",
    "eliminar_tarea_propia",
    "eliminar_definitivamente",
    "eliminar_definitivamente_propia",
    "restaurar_tarea",
    "hacer_checkin",
    "crear_en_espera",
    "quitar_en_espera",
    "crear_rama_desde_espera",
    "traer_cambios",
    "devolver_cambios_prestados",
    "eliminar_cambios_ajenos",
    "tarea_cerrada_por_deteccion",
    "asignar_revision",
    "autorizar_merge",
    "rechazar_revision",
];

/// Máximo de ancestros que puede tener una tarea en `tareas`:
/// `tarea general (0) -> subtarea (1) -> … -> (5)`, que junto con `/main/dev` y la
/// propia tarea suman los niveles máximos de rama ([`crate::ramas::MAX_NIVELES`]).
const MAX_ANCESTROS_TAREA: usize = crate::ramas::MAX_NIVELES - 3;

/// Valor de `modo_trabajo` de una tarea que ya tiene su rama.
const MODO_RAMA: &str = "rama";

/// Quién ejecuta una acción sobre tareas (con su rol ya verificado).
#[derive(Debug, Clone)]
pub struct AutorTarea<'a> {
    pub email: &'a str,
    pub rol: Rol,
}

/// Datos para crear una tarea (`crear_tarea`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatosNuevaTarea {
    pub titulo: String,
    #[serde(default)]
    pub detalles: String,
    pub tipo: TipoTarea,
    #[serde(default)]
    pub tarea_padre_id: Option<String>,
    #[serde(default)]
    pub sprint_id: Option<String>,
    #[serde(default)]
    pub backlog_id: Option<String>,
    #[serde(default)]
    pub con_fecha: bool,
    #[serde(default)]
    pub fecha_limite: Option<String>,
}

/// Cada subtarea incluida al crear una tarea general (`crear_tarea_con_subtareas`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatosSubtareaNueva {
    pub tipo: TipoTarea,
    pub titulo: String,
    #[serde(default)]
    pub detalles: String,
}

/// Datos para `crear_tarea_con_subtareas`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatosNuevaTareaConSubtareas {
    pub titulo: String,
    #[serde(default)]
    pub detalles: String,
    pub tipo: TipoTarea,
    #[serde(default)]
    pub tarea_padre_id: Option<String>,
    #[serde(default)]
    pub sprint_id: Option<String>,
    #[serde(default)]
    pub backlog_id: Option<String>,
    #[serde(default)]
    pub con_fecha: bool,
    #[serde(default)]
    pub fecha_limite: Option<String>,
    #[serde(default)]
    pub subtareas: Vec<DatosSubtareaNueva>,
}

/// Deserializa un campo opcional donde `undefined` (ausente) es `None` (no
/// tocar), `null` es `Some(None)` (limpiar) y `"valor"` es `Some(Some("valor"))`.
mod campo_anulable {
    use super::*;

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<String>::deserialize(deserializer).map(Some)
    }
}

/// Campos editables con `editar_tarea`. Solo los presentes (`Some`) se tocan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CambiosTarea {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub titulo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detalles: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tipo: Option<TipoTarea>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "campo_anulable::deserialize"
    )]
    pub sprint_id: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "campo_anulable::deserialize"
    )]
    pub backlog_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub con_fecha: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "campo_anulable::deserialize"
    )]
    pub fecha_limite: Option<Option<String>>,
}

/// `payload` del evento `crear_tarea_con_subtareas`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PayloadTareaConSubtareas {
    tarea: Tarea,
    subtareas: Vec<Tarea>,
}

/// `payload` del evento `editar_tarea`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PayloadEditarTarea {
    id: String,
    cambios: CambiosTarea,
}

/// `payload` del evento `mover_tarea` (#330).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PayloadMoverTarea {
    id: String,
    padre_id: String,
}

/// Rama asignada a un ancestro sin rama al tomar o asignar una subtarea (#96, #98).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RamaAncestro {
    pub id: String,
    pub rama_asociada: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultimo_changeset_visto: Option<i64>,
}

/// `payload` del evento `tomar_tarea` (#96) y `asignar_tarea` (#98).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadTomarTarea {
    pub id: String,
    pub asignado_a: String,
    pub rama_asociada: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultimo_changeset_visto: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ramas_ancestros: Vec<RamaAncestro>,
}

/// `payload` del evento `desasignar_tarea` (#98).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadDesasignarTarea {
    pub id: String,
    /// "Nadie" en Asignar sobre una tarea con check-ins (solo Líder/Administrador): se quita el
    /// responsable y la tarea conserva su estado, su rama y su trabajo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conservar_estado: bool,
}

/// `payload` del evento `cambiar_estado` (#99).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadCambiarEstado {
    pub id: String,
    pub estado: EstadoTarea,
    /// Día local de quien termina la tarea; se conserva igual al reproducir el evento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fecha_completada: Option<String>,
}

/// Respuesta de [`cambiar_estado`] (#99): tareas actualizadas y posibles
/// tareas origen con cambios prestados vigentes al pasar a revisión.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResultadoCambioEstado {
    pub tareas: Vec<Tarea>,
    pub aviso_prestamos: Vec<String>,
}

/// `payload` del evento `restaurar_tarea`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadRestaurarTarea {
    pub id: String,
}

/// `payload` del evento `borrar_progreso` (#100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadBorrarProgreso {
    pub id: String,
}

/// `payload` del evento `reabrir_tarea` (#100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadReabrirTarea {
    pub id: String,
    pub motivo: String,
}

/// `payload` de `aprobar_tareas` (#101).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadAprobarTareas {
    pub ids: Vec<String>,
}

/// `payload` de `advertir_tarea_pendiente` (#101).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadAdvertirTarea {
    pub id: String,
    pub mensaje: String,
}

/// `payload` de `proponer_edicion` (#102).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadProponerEdicion {
    pub id: String,
    pub edicion_id: String,
    pub titulo: String,
    pub detalles: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motivo: Option<String>,
    pub fecha: String,
}

/// Respuesta de `proponer_edicion` con la tarea ya actualizada y la fila pendiente (#102).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultadoProponerEdicion {
    pub tarea: Tarea,
    pub edicion: ediciones::EdicionPendiente,
}

/// `payload` de `eliminar_tarea` (#103).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadEliminarTarea {
    pub id: String,
    pub justificacion: String,
}

/// `payload` de `tarea_cerrada_por_deteccion` (#104).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadTareaCerradaDeteccion {
    pub id: String,
    pub fecha_completada: String,
}

/// Datos para registrar un check-in ejecutado desde BranchBoard (#105).
#[derive(Debug, Clone)]
pub struct DatosCheckin<'a> {
    pub tarea_id: &'a str,
    pub changeset: i64,
    pub titulo: &'a str,
    pub descripcion: &'a str,
    pub tipo: TipoTarea,
}

/// `payload` de `hacer_checkin` (#105).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadHacerCheckin {
    pub commit: commits::Commit,
    pub changeset: i64,
}

/// Respuesta de `cambios_pendientes` con guardia de rama del workspace (#105).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendientesRama {
    pub rama_actual: String,
    pub en_rama_esperada: bool,
    pub archivos: Vec<String>,
    #[serde(default)]
    pub archivos_detallados: Vec<crate::actividad_pendiente::ArchivoPendiente>,
    #[serde(default)]
    pub actividad: Vec<crate::actividad_pendiente::ActividadPendiente>,
}

/// Datos para convertir una subtarea "En espera" en subtarea con rama propia (#106).
#[derive(Debug, Clone)]
pub struct DatosRamaDesdeEspera<'a> {
    pub espera_id: &'a str,
    pub titulo: &'a str,
    pub detalles: &'a str,
    pub tipo: TipoTarea,
    pub asignado_a: &'a str,
    pub rama: &'a str,
    pub ultimo_changeset_visto: i64,
}

/// `payload` de `crear_rama_desde_espera` (#106).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadCrearRamaDesdeEspera {
    pub id: String,
    pub titulo: String,
    pub detalles: String,
    pub tipo: TipoTarea,
    pub asignado_a: String,
    pub rama: String,
    pub ultimo_changeset_visto: i64,
}

/// Ramas resueltas al validar un préstamo `traer_cambios` (#108).
#[derive(Debug, Clone, PartialEq)]
pub struct DestinoYOrigenPrestamo {
    pub destino_id: String,
    pub origen_id: String,
    pub rama_destino: String,
    pub rama_origen: String,
}

/// Datos para registrar un préstamo `traer_cambios` en `ops/` (#108).
#[derive(Debug, Clone)]
pub struct DatosTraerCambios<'a> {
    pub destino_id: &'a str,
    pub origen_id: &'a str,
    pub hash: Option<&'a str>,
    pub changeset_merge: i64,
    pub archivos: Vec<String>,
}

/// `payload` de `traer_cambios` (#108).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadTraerCambios {
    pub prestamo: commits::CambioPrestado,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ultimo_changeset_visto: Option<i64>,
}

/// `payload` de `devolver_cambios_prestados` (#108).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadDevolverCambios {
    pub prestamo_id: String,
    pub quitado_en: String,
    pub quitado_por: String,
}

/// `payload` de `eliminar_cambios_ajenos` (#109).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadEliminarCambiosAjenos {
    pub prestamo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changeset_limpio: Option<i64>,
}

/// Alerta en pantalla cuando el workspace está en `main`, `dev` o una rama que no
/// pertenece al usuario y tiene cambios significativos (#111). Solo avisa; nunca deshace.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertaRamaAjena {
    pub rama_actual: String,
    pub tarea_ajena_id: Option<String>,
    pub dueno_rama: Option<String>,
    pub rama_sugerida: Option<String>,
    pub tarea_sugerida_id: Option<String>,
    pub archivos: Vec<String>,
    pub mensaje: String,
}

/// `payload` de `asignar_revision` (#107).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadAsignarRevision {
    pub id: String,
    pub revisor: String,
}

/// `payload` de `autorizar_merge` (#107): el merge ya se hizo en el servidor
/// (changeset `changeset` en `destino`; `None` si la rama ya estaba conectada).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadAutorizarMerge {
    pub id: String,
    pub destino: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changeset: Option<i64>,
    pub fecha_completada: String,
}

/// `payload` de `rechazar_revision` (#107).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayloadRechazarRevision {
    pub id: String,
    pub motivo: String,
}

/// Lo que hay que mergear al autorizar una tarea (#107), ya validado y antes
/// de tocar el servidor: su rama y la rama destino (`/main/dev` para una tarea
/// general, la rama del padre para una subtarea).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanMerge {
    pub tarea: Tarea,
    pub origen: String,
    pub destino: String,
    /// Líder/Administrador sobre su propia tarea, sin pasar por revisión.
    pub merge_directo: bool,
}

/// Merge que el servidor no pudo hacer solo (#107): la tarea no cambia y el
/// frontend muestra la alerta con estos archivos.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConflictoMerge {
    pub origen: String,
    pub destino: String,
    pub archivos: Vec<String>,
    pub mensaje: String,
}

/// Respuesta de `autorizar_merge` (#107).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResultadoAutorizacion {
    pub tareas: Vec<Tarea>,
    pub conflicto: Option<ConflictoMerge>,
}

/// Información de una colisión de doble toma (#97) entre dos eventos `tomar_tarea`.
#[derive(Debug, Clone, PartialEq)]
pub struct InfoDobleToma {
    pub tarea_id: String,
    pub titulo: String,
    pub ganador: String,
    pub rama_ganador: String,
    pub perdedor: String,
    pub rama_perdedor: String,
    pub cs_inicial_perdedor: Option<i64>,
    pub evento_perdedor_id: String,
    /// Si `Some`, el evento entrante era anterior al que estaba aplicado en local
    /// y debe reemplazar al actual cuando la rama del perdedor no tenga changesets.
    pub revertir_a_entrante: Option<PayloadTomarTarea>,
}

fn limpiar_opcional(valor: Option<String>) -> Option<String> {
    valor.and_then(|s| {
        let t = s.trim().to_string();
        (!t.is_empty()).then_some(t)
    })
}

fn validar_tipo_creacion(tipo: TipoTarea) -> Resultado<()> {
    if tipo == TipoTarea::SinDefinir {
        return Err(Error::Validacion(
            "El tipo 'Sin definir' es exclusivo de la subtarea En espera".into(),
        ));
    }
    Ok(())
}

/// Comprueba que `id_padre` exista, no esté en la Papelera y no supere el
/// límite de niveles de anidación (`MAX_ANCESTROS_TAREA`). Devuelve cuántos
/// ancestros tendrá la nueva tarea (1 = hija directa de una tarea general).
fn validar_padre(c: &Connection, id_padre: &str) -> Resultado<usize> {
    let mut actual_id = Some(id_padre.to_string());
    let mut niveles = 0usize;
    while let Some(id) = actual_id {
        let padre = db_tareas::obtener(c, &id)?;
        if padre.eliminada {
            return Err(Error::Validacion(format!(
                "La tarea padre {id} está en la Papelera"
            )));
        }
        niveles += 1;
        if niveles > MAX_ANCESTROS_TAREA {
            return Err(Error::Validacion(
                "No se puede crear la subtarea: superaría el límite de 8 niveles de ramas".into(),
            ));
        }
        actual_id = padre.tarea_padre_id;
    }
    Ok(niveles)
}

fn armar_nueva_tarea(
    id: String,
    datos: &DatosNuevaTarea,
    autor: &AutorTarea<'_>,
    hoy: &str,
) -> Resultado<Tarea> {
    let titulo = datos.titulo.trim();
    if titulo.is_empty() {
        return Err(Error::Validacion("El título es obligatorio".into()));
    }
    validar_tipo_creacion(datos.tipo)?;
    let fecha_limite = if datos.con_fecha {
        limpiar_opcional(datos.fecha_limite.clone())
    } else {
        None
    };
    let mut t = Tarea::nueva(&id, titulo, datos.tipo, &normalizar_email(autor.email), hoy);
    t.detalles = datos.detalles.trim().to_string();
    t.tarea_padre_id = limpiar_opcional(datos.tarea_padre_id.clone());
    t.pendiente_aprobacion = !autor.rol.es_lider_o_admin();
    t.sprint_id = limpiar_opcional(datos.sprint_id.clone());
    t.backlog_id = limpiar_opcional(datos.backlog_id.clone());
    t.con_fecha = datos.con_fecha;
    t.fecha_limite = fecha_limite;
    Ok(t)
}

/// Lista todas las tareas del proyecto (en orden de creación, con
/// `edicion_pendiente` calculada).
pub fn listar(c: &Connection) -> Resultado<Vec<Tarea>> {
    db_tareas::listar(c)
}

/// Lista las tareas en Papelera ordenadas de la eliminación más reciente a la
/// más antigua (#103).
pub fn listar_papelera(c: &Connection) -> Resultado<Vec<Tarea>> {
    db_tareas::listar_papelera(c)
}

/// Crea una tarea y publica el evento `crear_tarea` en `ops/`.
/// Queda `pendiente_aprobacion = true` si quien la crea no es Líder ni Administrador.
pub fn crear(
    c: &Connection,
    autor: &AutorTarea<'_>,
    datos: &DatosNuevaTarea,
    ahora: &str,
    hoy: &str,
) -> Resultado<Tarea> {
    let padre_id = limpiar_opcional(datos.tarea_padre_id.clone());
    if let Some(ref pid) = padre_id {
        validar_padre(c, pid)?;
    }
    let id = db_tareas::siguiente_id(c, padre_id.as_deref())?;
    let mut datos_limpios = datos.clone();
    datos_limpios.tarea_padre_id = padre_id;
    let nueva = armar_nueva_tarea(id, &datos_limpios, autor, hoy)?;

    let mut ev = Evento::nuevo(
        "crear_tarea",
        Some(&nueva.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&nueva)
            .map_err(|e| Error::Interno(format!("no se pudo serializar la tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| aplicar_crear_tarea(tx, &nueva, ahora, true))?;
    db_tareas::obtener(c, &nueva.id)
}

/// Crea una tarea y, si trae subtareas, las crea encadenadas a ella en una sola
/// operación y un solo evento (`crear_tarea_con_subtareas`). Si `subtareas`
/// viene vacío, delega en [`crear`].
pub fn crear_con_subtareas(
    c: &Connection,
    autor: &AutorTarea<'_>,
    datos: &DatosNuevaTareaConSubtareas,
    ahora: &str,
    hoy: &str,
) -> Resultado<Vec<Tarea>> {
    let raiz_datos = DatosNuevaTarea {
        titulo: datos.titulo.clone(),
        detalles: datos.detalles.clone(),
        tipo: datos.tipo,
        tarea_padre_id: datos.tarea_padre_id.clone(),
        sprint_id: datos.sprint_id.clone(),
        backlog_id: datos.backlog_id.clone(),
        con_fecha: datos.con_fecha,
        fecha_limite: datos.fecha_limite.clone(),
    };
    if datos.subtareas.is_empty() {
        let unica = crear(c, autor, &raiz_datos, ahora, hoy)?;
        return Ok(vec![unica]);
    }

    let padre_id = limpiar_opcional(datos.tarea_padre_id.clone());
    let niveles_raiz = match padre_id {
        Some(ref pid) => validar_padre(c, pid)?,
        None => 0,
    };
    if niveles_raiz + 1 > MAX_ANCESTROS_TAREA {
        return Err(Error::Validacion(
            "No se pueden agregar subtareas en este nivel: superaría el límite de 8 niveles de ramas"
                .into(),
        ));
    }

    let id_raiz = db_tareas::siguiente_id(c, padre_id.as_deref())?;
    let mut raiz_limpia = raiz_datos;
    raiz_limpia.tarea_padre_id = padre_id;
    let tarea_raiz = armar_nueva_tarea(id_raiz.clone(), &raiz_limpia, autor, hoy)?;

    let mut subtareas = Vec::with_capacity(datos.subtareas.len());
    for (idx, sub) in datos.subtareas.iter().enumerate() {
        let sub_datos = DatosNuevaTarea {
            titulo: sub.titulo.clone(),
            detalles: sub.detalles.clone(),
            tipo: sub.tipo,
            tarea_padre_id: Some(id_raiz.clone()),
            sprint_id: tarea_raiz.sprint_id.clone(),
            backlog_id: tarea_raiz.backlog_id.clone(),
            con_fecha: false,
            fecha_limite: None,
        };
        let sub_id = format!("{id_raiz}-{}", idx + 1);
        subtareas.push(armar_nueva_tarea(sub_id, &sub_datos, autor, hoy)?);
    }

    let payload = PayloadTareaConSubtareas {
        tarea: tarea_raiz.clone(),
        subtareas: subtareas.clone(),
    };
    let mut ev = Evento::nuevo(
        "crear_tarea_con_subtareas",
        Some(&tarea_raiz.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar las tareas: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_crear_tarea_con_subtareas(tx, &payload, ahora)
    })?;

    let mut creadas = Vec::with_capacity(1 + subtareas.len());
    creadas.push(db_tareas::obtener(c, &tarea_raiz.id)?);
    for st in &subtareas {
        creadas.push(db_tareas::obtener(c, &st.id)?);
    }
    Ok(creadas)
}

/// Edita los campos permitidos de una tarea (`editar_tarea`) y publica el
/// evento en `ops/`.
///
/// Permiso:
/// - **Líder o Administrador**: puede editar cualquier tarea no eliminada.
/// - **Creador** (Desarrollador, Tester o Colaborador externo): solo su propia
///   tarea mientras siga `pendiente_aprobacion = true`.
pub fn editar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    cambios: &CambiosTarea,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadEditarTarea {
        id: id.to_string(),
        cambios: cambios.clone(),
    };
    let mut ev = Evento::nuevo(
        "editar_tarea",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar la edición: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_editar_tarea(tx, autor.email, Some(autor.rol), &payload)
    })?;
    db_tareas::obtener(c, id)
}

/// Mete la tarea `id`, con sus subtareas, dentro de `padre_id` (`mover_tarea`, #330).
/// Conserva su id, su rama y su sprint. Reglas en [`validar_movimiento`]; permiso como en
/// [`editar`]. Devuelve la tarea movida y, si estaba en otra general, esa general.
pub fn mover(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    padre_id: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let payload = PayloadMoverTarea {
        id: id.trim().to_string(),
        padre_id: padre_id.trim().to_string(),
    };
    let padre_anterior = db_tareas::obtener(c, &payload.id)?.tarea_padre_id;
    let mut ev = Evento::nuevo(
        "mover_tarea",
        Some(&payload.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar mover_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_mover_tarea(tx, autor.email, Some(autor.rol), &payload)
    })?;

    let mut cambiadas = vec![db_tareas::obtener(c, &payload.id)?];
    if let Some(pid) = padre_anterior {
        cambiadas.push(db_tareas::obtener(c, &pid)?);
    }
    Ok(cambiadas)
}

/// Niveles que ocupa `id` hacia abajo, contándose: 1 si no tiene subtareas activas.
fn altura_subarbol(c: &Connection, id: &str) -> Resultado<usize> {
    let mut altura = 0;
    let mut nivel = vec![id.to_string()];
    while !nivel.is_empty() {
        altura += 1;
        let mut siguiente = Vec::new();
        for actual in &nivel {
            for h in db_tareas::hijas(c, actual)? {
                if !h.eliminada {
                    siguiente.push(h.id);
                }
            }
        }
        nivel = siguiente;
    }
    Ok(altura)
}

/// Reglas para mover (#330): la que se mueve está en `'por hacer'` (asignada o no) y la que la recibe
/// no está en revisión ni terminada; sin ciclos y sin pasar el límite de niveles.
fn validar_movimiento(c: &Connection, tarea: &Tarea, destino: &Tarea) -> Resultado<()> {
    let no = |motivo: String| Err(Error::Validacion(motivo));
    if tarea.eliminada || destino.eliminada {
        let id = if tarea.eliminada {
            &tarea.id
        } else {
            &destino.id
        };
        return no(format!("La tarea {id} está en la Papelera"));
    }
    if tarea.estado != EstadoTarea::PorHacer {
        return no(format!(
            "Solo se puede mover una tarea sin asignar o por hacer; {} está en '{}'",
            tarea.id,
            tarea.estado.como_texto()
        ));
    }
    if tarea.tipo == TipoTarea::SinDefinir || destino.tipo == TipoTarea::SinDefinir {
        return no("Una tarea En espera no se puede mover ni recibir subtareas".into());
    }
    if matches!(
        destino.estado,
        EstadoTarea::EnRevision | EstadoTarea::Terminada
    ) {
        return no(format!(
            "{} está en '{}' y no puede recibir subtareas",
            destino.id,
            destino.estado.como_texto()
        ));
    }
    if tarea.tarea_padre_id.as_deref() == Some(destino.id.as_str()) {
        return no(format!("{} ya es subtarea de {}", tarea.id, destino.id));
    }
    if let Some(ref correo) = tarea.asignado_a {
        if rol_de(c, correo)? == Some(Rol::ColaboradorExterno) {
            return no(format!(
                "{} es de un colaborador externo, que solo puede tener tareas individuales",
                tarea.id
            ));
        }
    }

    let mut ancestros = 0usize;
    let mut actual = Some(destino.id.clone());
    while let Some(id) = actual {
        if id == tarea.id {
            return no(format!(
                "No se puede mover {} dentro de sí misma ni de una de sus subtareas",
                tarea.id
            ));
        }
        let t = db_tareas::obtener(c, &id)?;
        if t.eliminada {
            return no(format!("La tarea padre {id} está en la Papelera"));
        }
        ancestros += 1;
        actual = t.tarea_padre_id;
    }
    if ancestros + altura_subarbol(c, &tarea.id)? - 1 > MAX_ANCESTROS_TAREA {
        return no(format!(
            "No se puede mover {}: superaría el límite de 8 niveles de ramas",
            tarea.id
        ));
    }
    Ok(())
}

/// `true` si `tarea` no es subtarea de otra (`tarea_padre_id == None`) ni tiene
/// subtareas propias no eliminadas. Es la condición para que un Colaborador
/// externo pueda tomarla o recibirla asignada.
pub fn es_tarea_individual(c: &Connection, tarea: &Tarea) -> Resultado<bool> {
    if tarea.tarea_padre_id.is_some() {
        return Ok(false);
    }
    let hijas = db_tareas::hijas(c, &tarea.id)?;
    Ok(hijas.iter().all(|h| h.eliminada))
}

fn cadena_hacia_raiz(c: &Connection, tarea: &Tarea, accion: &str) -> Resultado<Vec<TareaDeCadena>> {
    let mut inversa = vec![TareaDeCadena {
        id: tarea.id.clone(),
        titulo: tarea.titulo.clone(),
        rama: tarea.rama_asociada.clone(),
    }];
    let mut padre_id = tarea.tarea_padre_id.clone();
    let mut ancestros = 0usize;
    while let Some(pid) = padre_id {
        let padre = db_tareas::obtener(c, &pid)?;
        if padre.eliminada {
            return Err(Error::Validacion(format!(
                "La tarea padre {} está en la Papelera",
                padre.id
            )));
        }
        ancestros += 1;
        if ancestros > MAX_ANCESTROS_TAREA {
            return Err(Error::Validacion(format!(
                "No se puede {accion} la tarea: superaría el límite de 8 niveles de ramas"
            )));
        }
        inversa.push(TareaDeCadena {
            id: padre.id.clone(),
            titulo: padre.titulo.clone(),
            rama: padre.rama_asociada.clone(),
        });
        padre_id = padre.tarea_padre_id;
    }
    inversa.reverse();
    Ok(inversa)
}

fn armar_payload_rama(
    cadena: &[TareaDeCadena],
    creadas: &[(String, Rama)],
    asignado_a: String,
    etiqueta_vacio: &str,
) -> Resultado<PayloadTomarTarea> {
    let objetivo = cadena
        .last()
        .ok_or_else(|| Error::Validacion(etiqueta_vacio.to_string()))?;
    let (rama_asociada, ultimo_changeset_visto) =
        match creadas.iter().find(|(tid, _)| tid == &objetivo.id) {
            Some((_, r)) => (r.name.clone(), Some(r.head_changeset)),
            None => match objetivo.rama {
                Some(ref r) => (r.clone(), None),
                None => {
                    return Err(Error::Validacion(format!(
                        "Falta la rama creada para la tarea {}",
                        objetivo.id
                    )))
                }
            },
        };

    let mut ramas_ancestros = Vec::new();
    for paso in &cadena[..cadena.len() - 1] {
        if let Some((_, r)) = creadas.iter().find(|(tid, _)| tid == &paso.id) {
            ramas_ancestros.push(RamaAncestro {
                id: paso.id.clone(),
                rama_asociada: r.name.clone(),
                ultimo_changeset_visto: Some(r.head_changeset),
            });
        } else if paso.rama.is_none() {
            return Err(Error::Validacion(format!(
                "Falta la rama creada para la tarea padre {}",
                paso.id
            )));
        }
    }

    Ok(PayloadTomarTarea {
        id: objetivo.id.clone(),
        asignado_a,
        rama_asociada,
        ultimo_changeset_visto,
        ramas_ancestros,
    })
}

/// Valida que `autor` pueda tomar la tarea `id` y arma la cadena desde la tarea
/// general hasta `id` (inclusive) para [`crate::ramas::crear_ramas_de_cadena`].
pub fn cadena_para_tomar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
) -> Resultado<Vec<TareaDeCadena>> {
    let tarea = db_tareas::obtener(c, id.trim())?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede tomar",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::PorHacer || tarea.asignado_a.is_some() {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está asignada o no está por hacer",
            tarea.id
        )));
    }
    if autor.rol == Rol::ColaboradorExterno && !es_tarea_individual(c, &tarea)? {
        return Err(Error::Validacion(
            "Solo puedes tomar tareas individuales".into(),
        ));
    }
    cadena_hacia_raiz(c, &tarea, "tomar")
}

/// Registra en la base local y publica en `ops/` el evento `tomar_tarea` una vez
/// que se crearon las ramas en Unity VC y se cambió el workspace local.
/// Devuelve todas las tareas de `cadena` actualizadas (ancestros + la tarea tomada).
pub fn registrar_toma(
    c: &Connection,
    autor: &AutorTarea<'_>,
    cadena: &[TareaDeCadena],
    creadas: &[(String, Rama)],
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let asignado_a = normalizar_email(autor.email);
    let payload = armar_payload_rama(
        cadena,
        creadas,
        asignado_a.clone(),
        "No hay tarea para tomar",
    )?;
    let mut ev = Evento::nuevo(
        "tomar_tarea",
        Some(&payload.id),
        &asignado_a,
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar tomar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_tomar_tarea(tx, autor.email, Some(autor.rol), &payload, ahora)
    })?;

    cadena
        .iter()
        .map(|paso| db_tareas::obtener(c, &paso.id))
        .collect()
}

/// Toma la tarea `id` (`tomar_tarea`, issue #96): valida permisos y cadena de
/// ancestros, ejecuta `preparar_ramas_y_workspace` (creación de ramas en el
/// servidor + `cm switch` en el workspace local) y publica el evento en `ops/`.
pub fn tomar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    preparar_ramas_y_workspace: impl FnOnce(&[TareaDeCadena]) -> Resultado<Vec<(String, Rama)>>,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let cadena = cadena_para_tomar(c, autor, id)?;
    let creadas = preparar_ramas_y_workspace(&cadena)?;
    registrar_toma(c, autor, &cadena, &creadas, ahora)
}

/// Valida que `autor` (Líder/Admin) pueda asignar `id` a `email_destinatario`
/// y arma la cadena desde la tarea general hasta `id` (inclusive) (#98).
pub fn cadena_para_asignar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    email_destinatario: &str,
) -> Resultado<Vec<TareaDeCadena>> {
    if !matches!(autor.rol, Rol::Lider | Rol::Administrador) {
        return Err(Error::Validacion(
            "Solo un Líder o Administrador puede asignar tareas".into(),
        ));
    }
    let dest = normalizar_email(email_destinatario);
    let usuario = usuarios::buscar(c, &dest)?
        .ok_or_else(|| Error::Validacion(format!("El usuario {dest} no existe en el proyecto")))?;
    let tarea = db_tareas::obtener(c, id.trim())?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede asignar",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if db_tareas::hijas(c, &tarea.id)?.iter().any(|h| !h.eliminada) {
        return Err(Error::Validacion(
            "No se puede asignar una tarea que tiene subtareas".into(),
        ));
    }
    if usuario.rol == Rol::ColaboradorExterno && !es_tarea_individual(c, &tarea)? {
        return Err(Error::Validacion(
            "Un colaborador externo solo puede recibir tareas individuales".into(),
        ));
    }
    if tarea.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(dest.as_str()) {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está asignada a {dest}",
            tarea.id
        )));
    }
    cadena_hacia_raiz(c, &tarea, "asignar")
}

/// Registra en la base local y publica en `ops/` el evento `asignar_tarea` (#98).
/// A diferencia de `tomar_tarea`, nunca cambia el workspace de quien asigna.
pub fn registrar_asignacion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    cadena: &[TareaDeCadena],
    creadas: &[(String, Rama)],
    email_destinatario: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let dest = normalizar_email(email_destinatario);
    let payload = armar_payload_rama(cadena, creadas, dest, "No hay tarea para asignar")?;
    let mut ev = Evento::nuevo(
        "asignar_tarea",
        Some(&payload.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar asignar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_asignar_tarea(tx, autor.email, Some(autor.rol), &payload, ahora)
    })?;

    cadena
        .iter()
        .map(|paso| db_tareas::obtener(c, &paso.id))
        .collect()
}

/// Asigna la tarea `id` a `email_destinatario` (`asignar_tarea`, #98):
/// crea en Unity VC solo las ramas que falten (sin tocar el workspace local)
/// y publica el evento en `ops/` con notificación `tarea_asignada`.
pub fn asignar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    email_destinatario: &str,
    preparar_ramas: impl FnOnce(&[TareaDeCadena]) -> Resultado<Vec<(String, Rama)>>,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let cadena = cadena_para_asignar(c, autor, id, email_destinatario)?;
    let creadas = if cadena.iter().any(|p| p.rama.is_none()) {
        preparar_ramas(&cadena)?
    } else {
        Vec::new()
    };
    registrar_asignacion(c, autor, &cadena, &creadas, email_destinatario, ahora)
}

fn descendientes_activos(c: &Connection, padre_id: &str) -> Resultado<Vec<Tarea>> {
    let mut todos = Vec::new();
    let mut cola = vec![padre_id.to_string()];
    while let Some(actual) = cola.pop() {
        for hija in db_tareas::hijas(c, &actual)? {
            if !hija.eliminada {
                cola.push(hija.id.clone());
                todos.push(hija);
            }
        }
    }
    Ok(todos)
}

/// Suelta la tarea `id` (`desasignar_tarea`, #98): quita el responsable y deja la
/// tarea y sus subtareas activas en `'por hacer'`. Rechaza si hay check-ins.
pub fn desasignar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let tarea = db_tareas::obtener(c, id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede soltar",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if tarea.asignado_a.is_none() && tarea.estado == EstadoTarea::PorHacer {
        return Err(Error::Validacion(format!(
            "La tarea {} no está asignada",
            tarea.id
        )));
    }
    if !commits::de_tarea(c, &tarea.id)?.is_empty() {
        return Err(Error::Validacion(format!(
            "No se puede soltar la tarea {} porque ya tiene envíos",
            tarea.id
        )));
    }
    for sub in descendientes_activos(c, &tarea.id)? {
        if !commits::de_tarea(c, &sub.id)?.is_empty() {
            return Err(Error::Validacion(format!(
                "No se puede soltar la tarea {} porque la subtarea {} ya tiene envíos",
                tarea.id, sub.id
            )));
        }
    }

    let payload = PayloadDesasignarTarea {
        id: tarea.id.clone(),
        conservar_estado: false,
    };
    let mut ev = Evento::nuevo(
        "desasignar_tarea",
        Some(&tarea.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar desasignar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_desasignar_tarea(tx, Some(autor.rol), &payload)
    })?;
    db_tareas::obtener(c, &tarea.id)
}

/// "Nadie" en el selector de Asignar (Líder/Administrador): sin check-ins es lo mismo que soltarla
/// ([`desasignar`], vuelve a "por hacer"); con check-ins solo se quita el responsable y la tarea
/// conserva su estado, su rama y sus check-ins.
pub fn quitar_responsable(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    if !autor.rol.es_lider_o_admin() {
        return Err(Error::Validacion(
            "Solo un Líder o Administrador puede dejar una tarea sin responsable".into(),
        ));
    }
    let tarea = db_tareas::obtener(c, id.trim())?;
    let con_trabajo = !commits::de_tarea(c, &tarea.id)?.is_empty()
        || descendientes_activos(c, &tarea.id)?
            .iter()
            .map(|s| commits::de_tarea(c, &s.id).map(|l| !l.is_empty()))
            .collect::<Resultado<Vec<bool>>>()?
            .contains(&true);
    if !con_trabajo {
        return desasignar(c, autor, id, ahora);
    }
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if tarea.asignado_a.is_none() {
        return Err(Error::Validacion(format!(
            "La tarea {} no tiene responsable",
            tarea.id
        )));
    }
    let payload = PayloadDesasignarTarea {
        id: tarea.id.clone(),
        conservar_estado: true,
    };
    let mut ev = Evento::nuevo(
        "desasignar_tarea",
        Some(&tarea.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar desasignar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_desasignar_tarea(tx, Some(autor.rol), &payload)
    })?;
    db_tareas::obtener(c, &tarea.id)
}

fn origenes_prestamos_filtrados(
    c: &Connection,
    ids: &[String],
    solo_tocados: bool,
) -> Resultado<Vec<String>> {
    let mut origenes = Vec::new();
    for tid in ids {
        for p in commits::prestamos_vigentes(c, tid)? {
            if (!solo_tocados || !p.archivos_tocados.is_empty()) && !origenes.contains(&p.origen_id)
            {
                origenes.push(p.origen_id);
            }
        }
    }
    Ok(origenes)
}

fn prestamos_vigentes_origenes(c: &Connection, ids: &[String]) -> Resultado<Vec<String>> {
    origenes_prestamos_filtrados(c, ids, false)
}

fn prestamos_con_tocados_origenes(c: &Connection, ids: &[String]) -> Resultado<Vec<String>> {
    origenes_prestamos_filtrados(c, ids, true)
}

/// Cambia el estado de la tarea `id` (`cambiar_estado`, #99) aplicando todas las
/// reglas de negocio (subtareas, progreso/commits, préstamos, rol para terminar,
/// propagación hacia atrás y recálculo de padres de abajo hacia arriba).
pub fn cambiar_estado(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    estado: EstadoTarea,
    ahora: &str,
) -> Resultado<ResultadoCambioEstado> {
    let id = id.trim();
    let payload = PayloadCambiarEstado {
        id: id.to_string(),
        estado,
        fecha_completada: (estado == EstadoTarea::Terminada)
            .then(|| fecha_de_iso_en_zona(ahora, &chrono::Local)),
    };
    let mut ev = Evento::nuevo(
        "cambiar_estado",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar cambiar_estado: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    let mut aviso_prestamos = Vec::new();
    eventos::publicar(c, &ev, |tx| {
        aviso_prestamos =
            aplicar_cambiar_estado(tx, autor.email, Some(autor.rol), &payload, ahora)?;
        Ok(())
    })?;

    Ok(ResultadoCambioEstado {
        tareas: db_tareas::listar(c)?,
        aviso_prestamos,
    })
}

/// Lista las ramas asociadas de `id` y su subárbol activo (de hojas hacia la raíz)
/// para revertirlas en Unity VC al borrar progreso (#100). Comprueba antes que se pueda borrar: lo que
/// se revierte en Unity VC ya no vuelve.
pub fn ramas_por_revertir(c: &Connection, id: &str) -> Resultado<Vec<String>> {
    let tarea = db_tareas::obtener(c, id.trim())?;
    exigir_progreso_borrable(&tarea)?;
    let mut ramas = Vec::new();
    for sub in descendientes_activos(c, &tarea.id)?.into_iter().rev() {
        if let Some(r) = sub.rama_asociada {
            if !ramas.contains(&r) {
                ramas.push(r);
            }
        }
    }
    if let Some(r) = tarea.rama_asociada {
        if !ramas.contains(&r) {
            ramas.push(r);
        }
    }
    Ok(ramas)
}

/// Borra commits, préstamos y progreso de `id` y su subárbol (#100), dejando
/// la tarea tomada y con su rama en `'por hacer'`.
pub fn borrar_progreso(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let id = id.trim();
    let payload = PayloadBorrarProgreso { id: id.to_string() };
    let mut ev = Evento::nuevo(
        "borrar_progreso",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar borrar_progreso: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| aplicar_borrar_progreso(tx, &payload))?;
    db_tareas::listar(c)
}

/// Reabre una tarea `'terminada'` a `'en revisión'` con motivo obligatorio (#100).
/// Tope 3 reaperturas; a partir de 3, solo el Administrador puede volver a reabrirla.
pub fn reabrir(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    motivo: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadReabrirTarea {
        id: id.to_string(),
        motivo: motivo.trim().to_string(),
    };
    let mut ev = Evento::nuevo(
        "reabrir_tarea",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar reabrir_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();

    eventos::publicar(c, &ev, |tx| {
        aplicar_reabrir_tarea(tx, Some(autor.rol), &payload, ahora)
    })?;
    db_tareas::obtener(c, id)
}

fn exigir_lider_o_admin(rol_conocido: Option<Rol>) -> Resultado<()> {
    if let Some(rol) = rol_conocido {
        if !rol.es_lider_o_admin() {
            return Err(Error::SinPermiso);
        }
    }
    Ok(())
}

/// Aprueba una tarea pendiente (`aprobar_tarea`, #101): solo Líder/Admin.
/// Pone `pendiente_aprobacion = false` sin tocar `estado`.
pub fn aprobar_tarea(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadDesasignarTarea {
        id: id.to_string(),
        conservar_estado: false,
    };
    let mut ev = Evento::nuevo(
        "aprobar_tarea",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar aprobar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_aprobar_tareas(tx, Some(autor.rol), std::slice::from_ref(&payload.id))
    })?;
    db_tareas::obtener(c, id)
}

/// Aprueba varias tareas pendientes en una sola operación (`aprobar_tareas`, #101).
pub fn aprobar_tareas(
    c: &Connection,
    autor: &AutorTarea<'_>,
    ids: &[String],
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let limpias: Vec<String> = ids
        .iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if limpias.is_empty() {
        return Err(Error::Validacion(
            "Selecciona al menos una tarea para aprobar".into(),
        ));
    }
    let payload = PayloadAprobarTareas { ids: limpias };
    let mut ev = Evento::nuevo(
        "aprobar_tareas",
        payload.ids.first().map(String::as_str),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar aprobar_tareas: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_aprobar_tareas(tx, Some(autor.rol), &payload.ids)
    })?;
    db_tareas::listar(c)
}

/// Edita campos de una tarea pendiente y la aprueba en la misma operación
/// (`editar_y_aprobar_tarea`, #101). Emite notificación `editada_aprobada` (#11).
pub fn editar_y_aprobar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    cambios: &CambiosTarea,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadEditarTarea {
        id: id.to_string(),
        cambios: cambios.clone(),
    };
    let mut ev = Evento::nuevo(
        "editar_y_aprobar_tarea",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!("no se pudo serializar editar_y_aprobar_tarea: {e}"))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_editar_y_aprobar_tarea(tx, Some(autor.rol), &payload, ahora)
    })?;
    db_tareas::obtener(c, id)
}

/// Envía una advertencia escrita al creador de una tarea pendiente sin aprobarla
/// (`advertir_tarea_pendiente`, #101). Emite notificación `advertencia` (#12).
pub fn advertir_pendiente(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    mensaje: &str,
    ahora: &str,
) -> Resultado<()> {
    let id = id.trim();
    let payload = PayloadAdvertirTarea {
        id: id.to_string(),
        mensaje: mensaje.trim().to_string(),
    };
    let mut ev = Evento::nuevo(
        "advertir_tarea_pendiente",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar advertir_tarea_pendiente: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_advertir_tarea_pendiente(tx, Some(autor.rol), &payload, ahora)
    })?;
    Ok(())
}

/// Ediciones pendientes registradas en la base local (#102).
pub fn listar_ediciones_pendientes(c: &Connection) -> Resultado<Vec<ediciones::EdicionPendiente>> {
    ediciones::listar(c)
}

/// Cualquier rol edita título y/o detalles en `'por hacer'` (`proponer_edicion`, #102).
/// Aplica de inmediato en `tareas`, suma si ya existía fila pendiente y notifica a Líderes/Admin.
#[allow(clippy::too_many_arguments)]
pub fn proponer_edicion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    titulo: &str,
    detalles: &str,
    motivo: Option<&str>,
    ahora: &str,
    hoy: &str,
) -> Resultado<ResultadoProponerEdicion> {
    let id = id.trim();
    let payload = PayloadProponerEdicion {
        id: id.to_string(),
        edicion_id: format!("EP-{id}-{ahora}"),
        titulo: titulo.to_string(),
        detalles: detalles.to_string(),
        motivo: limpiar_opcional(motivo.map(str::to_string)),
        fecha: hoy.to_string(),
    };
    let mut ev = Evento::nuevo(
        "proponer_edicion",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar proponer_edicion: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_proponer_edicion(tx, &ev.usuario, &payload, ahora)
    })?;
    Ok(ResultadoProponerEdicion {
        tarea: db_tareas::obtener(c, id)?,
        edicion: ediciones::de_tarea(c, id)?
            .ok_or_else(|| Error::Interno("No se encontró la edición pendiente guardada".into()))?,
    })
}

/// Líder/Admin confirma la edición pendiente de `id` (`aprobar_modificacion`, #102).
pub fn aprobar_modificacion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadDesasignarTarea {
        id: id.to_string(),
        conservar_estado: false,
    };
    let mut ev = Evento::nuevo(
        "aprobar_modificacion",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!("no se pudo serializar aprobar_modificacion: {e}"))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_aprobar_modificaciones(tx, Some(autor.rol), std::slice::from_ref(&payload.id))
    })?;
    db_tareas::obtener(c, id)
}

/// Líder/Admin confirma varias ediciones pendientes en una operación (`aprobar_modificaciones`, #102).
pub fn aprobar_modificaciones(
    c: &Connection,
    autor: &AutorTarea<'_>,
    ids: &[String],
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let limpias: Vec<String> = ids
        .iter()
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if limpias.is_empty() {
        return Err(Error::Validacion(
            "Selecciona al menos una edición para aprobar".into(),
        ));
    }
    let payload = PayloadAprobarTareas { ids: limpias };
    let mut ev = Evento::nuevo(
        "aprobar_modificaciones",
        payload.ids.first().map(String::as_str),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!("no se pudo serializar aprobar_modificaciones: {e}"))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_aprobar_modificaciones(tx, Some(autor.rol), &payload.ids)
    })?;
    db_tareas::listar(c)
}

/// Líder/Admin rechaza la edición pendiente de `id` y restaura sus valores anteriores (#102).
pub fn rechazar_modificacion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadDesasignarTarea {
        id: id.to_string(),
        conservar_estado: false,
    };
    let mut ev = Evento::nuevo(
        "rechazar_modificacion",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!("no se pudo serializar rechazar_modificacion: {e}"))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_rechazar_modificacion(tx, Some(autor.rol), &payload.id)
    })?;
    db_tareas::obtener(c, id)
}

/// Envía una tarea a la Papelera con cascada sobre sus subtareas activas (#103).
/// El creador puede eliminar las suyas; Líder/Administrador, cualquiera.
/// Limpia `pendiente_aprobacion` y ediciones pendientes,
/// y emite notificación `tarea_eliminada` (#13) al creador de cada tarea afectada.
/// Devuelve todas las tareas actualizadas (primero la raíz, luego las arrastradas).
pub fn eliminar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    justificacion: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let id = id.trim();
    let payload = PayloadEliminarTarea {
        id: id.to_string(),
        justificacion: justificacion.trim().to_string(),
    };
    let mut ev = Evento::nuevo(
        if autor.rol.es_lider_o_admin() {
            "eliminar_tarea"
        } else {
            "eliminar_tarea_propia"
        },
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar eliminar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    let mut afectadas = Vec::new();
    eventos::publicar(c, &ev, |tx| {
        afectadas = aplicar_eliminar_tarea(tx, Some(autor.rol), autor.email, &payload, ahora)?;
        Ok(())
    })?;
    Ok(afectadas)
}

/// Purga definitivamente una tarea de la Papelera y sus subtareas en Papelera (#103).
/// Líder y Administrador, cualquiera; los demás, solo lo que crearon (#333). Devuelve las filas
/// eliminadas en orden raíz -> hojas para que la capa de comandos purgue sus ramas de hojas hacia raíz.
pub fn eliminar_definitivamente(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let id = id.trim();
    let payload = PayloadDesasignarTarea {
        id: id.to_string(),
        conservar_estado: false,
    };
    let solo_de = (!autor.rol.es_lider_o_admin()).then_some(autor.email);
    let mut ev = Evento::nuevo(
        // El servidor solo deja publicar el primero a Líder y Administrador.
        if solo_de.is_none() {
            "eliminar_definitivamente"
        } else {
            "eliminar_definitivamente_propia"
        },
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar eliminar_definitivamente: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    let mut purgadas = Vec::new();
    eventos::publicar(c, &ev, |tx| {
        purgadas = aplicar_eliminar_definitivamente(tx, solo_de, id)?;
        Ok(())
    })?;
    Ok(purgadas)
}

/// Saca de la Papelera una tarea y las subtareas que se eliminaron junto con ella, tal como estaban.
/// Solo Líder o Administrador. Devuelve las filas restauradas, la raíz primero.
pub fn restaurar(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let payload = PayloadRestaurarTarea {
        id: id.trim().to_string(),
    };
    let mut ev = Evento::nuevo(
        "restaurar_tarea",
        Some(&payload.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar restaurar_tarea: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    let mut restauradas = Vec::new();
    eventos::publicar(c, &ev, |tx| {
        restauradas = aplicar_restaurar_tarea(tx, Some(autor.rol), &payload.id)?;
        Ok(())
    })?;
    Ok(restauradas)
}

/// Lo que se iría a la Papelera al eliminar `id`: la tarea y sus subtareas sin terminar.
pub fn afectadas_al_eliminar(c: &Connection, id: &str) -> Resultado<Vec<Tarea>> {
    let raiz = db_tareas::obtener(c, id.trim())?;
    let raiz_id = raiz.id.clone();
    let mut lista = vec![raiz];
    recolectar_descendientes_activas(c, &raiz_id, &mut lista)?;
    Ok(lista)
}

/// Purga de la Papelera todo lo que `autor` puede borrar (#333), un evento por tarea raíz.
pub fn vaciar_papelera(
    c: &Connection,
    autor: &AutorTarea<'_>,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let en_papelera: Vec<Tarea> = db_tareas::listar(c)?
        .into_iter()
        .filter(|t| t.eliminada)
        .collect();
    // Primero las que no cuelgan de otra: se llevan sus subtareas. Después, lo propio que quedó bajo
    // una tarea ajena.
    let cuelga = |t: &Tarea| {
        t.tarea_padre_id
            .as_ref()
            .is_some_and(|p| en_papelera.iter().any(|x| x.id == *p))
    };
    let (resto, raices): (Vec<&Tarea>, Vec<&Tarea>) = en_papelera.iter().partition(|t| cuelga(t));
    let mut purgadas: Vec<Tarea> = Vec::new();
    for t in raices.into_iter().chain(resto) {
        if purgadas.iter().any(|p| p.id == t.id) {
            continue;
        }
        match eliminar_definitivamente(c, autor, &t.id, ahora) {
            Ok(borradas) => purgadas.extend(borradas),
            Err(Error::SinPermiso) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(purgadas)
}

/// Actualiza los indicadores locales de detección (`ultimo_changeset_visto` y
/// `modificada`) en SQLite sin emitir evento a `ops/` (#104).
/// Devuelve `true` si la fila cambió.
pub fn actualizar_deteccion_local(
    c: &Connection,
    id: &str,
    ultimo_cs: Option<i64>,
    marcar_modificada: bool,
) -> Resultado<bool> {
    let mut tarea = db_tareas::obtener(c, id)?;
    let mut cambio = false;
    if let Some(cs) = ultimo_cs {
        if tarea.ultimo_changeset_visto != Some(cs) {
            tarea.ultimo_changeset_visto = Some(cs);
            cambio = true;
        }
    }
    if marcar_modificada && !tarea.modificada {
        tarea.modificada = true;
        cambio = true;
    }
    if cambio {
        db_tareas::actualizar(c, &tarea)?;
    }
    Ok(cambio)
}

/// Marca una tarea como `terminada` al detectar que su rama fue mergeada a su
/// padre en Unity VC (`tarea_cerrada_por_deteccion`, #104), emitiendo evento en `ops/`.
pub fn cerrar_por_deteccion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
    fecha_completada: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    // Reabierta: su rama sigue unida, así que se cerraría sola en la siguiente vuelta. La termina
    // quien autorice la unión.
    let tarea = db_tareas::obtener(c, id)?;
    if tarea.reaperturas > 0 {
        return Ok(tarea);
    }
    let payload = PayloadTareaCerradaDeteccion {
        id: id.to_string(),
        fecha_completada: fecha_completada.to_string(),
    };
    let mut ev = Evento::nuevo(
        "tarea_cerrada_por_deteccion",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar tarea_cerrada_por_deteccion: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_cerrar_por_deteccion(tx, id, fecha_completada)
    })?;
    db_tareas::obtener(c, id)
}

/// Verifica que `rama` corresponda a una tarea elegible para `hacer_checkin`
/// (existe, no eliminada ni terminada, sin subtareas activas y asignada al autor, #105).
pub fn tarea_para_checkin(c: &Connection, autor_email: &str, rama: &str) -> Resultado<Tarea> {
    let limpia = rama.trim().trim_end_matches('/');
    if limpia.is_empty() {
        return Err(Error::Validacion("Indica la rama de la tarea".into()));
    }
    let tarea = db_tareas::listar(c)?
        .into_iter()
        .find(|t| {
            !t.eliminada
                && t.rama_asociada
                    .as_deref()
                    .map(|r| r.trim_end_matches('/').eq_ignore_ascii_case(limpia))
                    .unwrap_or(false)
        })
        .ok_or_else(|| {
            Error::NoEncontrado(format!("No hay ninguna tarea activa en la rama {limpia}"))
        })?;
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if !descendientes_activos(c, &tarea.id)?.is_empty() {
        return Err(Error::Validacion(
            "Esta rama tiene subtareas: no envíes cambios en el padre, crea una rama".into(),
        ));
    }
    let autor = normalizar_email(autor_email);
    let asignado = tarea.asignado_a.as_deref().map(normalizar_email);
    if asignado.as_deref() != Some(autor.as_str()) {
        return Err(Error::SinPermiso);
    }
    Ok(tarea)
}

/// Resuelve la rama asociada de `id` para cambiar el workspace desde la guardia (#105).
pub fn rama_para_cambiar(c: &Connection, id: &str) -> Resultado<String> {
    let tarea = db_tareas::obtener(c, id.trim())?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    tarea
        .rama_asociada
        .ok_or_else(|| Error::Validacion("La tarea no tiene rama asignada".into()))
}

/// Valida tipo y da formato `título\n\ndescripción` para `cm checkin` (#105).
pub fn armar_comentario_checkin(
    titulo: &str,
    descripcion: &str,
    tipo: TipoTarea,
) -> Resultado<String> {
    validar_tipo_creacion(tipo)?;
    let titulo = titulo.trim();
    if titulo.is_empty() {
        return Err(Error::Validacion(
            "El título del envío es obligatorio".into(),
        ));
    }
    let desc = descripcion.trim();
    if desc.is_empty() {
        Ok(titulo.to_string())
    } else {
        Ok(format!("{titulo}\n\n{desc}"))
    }
}

/// Repara tareas que siguen por hacer aunque el polling ya haya leído check-ins.
/// Publica el último check-in confirmado con el evento existente: no ejecuta `cm`.
/// Se llama también cuando no hay changesets nuevos, para corregir datos anteriores.
pub fn iniciar_por_checkin_detectado(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    ahora: &str,
) -> Resultado<bool> {
    let tarea = db_tareas::obtener(c, id)?;
    if tarea.eliminada || tarea.estado != EstadoTarea::PorHacer || tarea.rama_asociada.is_none() {
        return Ok(false);
    }
    let ultimo = commits::de_tarea(c, id)?
        .into_iter()
        .filter_map(|commit| {
            commit
                .hash
                .parse::<i64>()
                .ok()
                .filter(|cs| *cs > 0)
                .map(|cs| (cs, commit))
        })
        .max_by_key(|(cs, _)| *cs);
    let Some((changeset, commit)) = ultimo else {
        return Ok(false);
    };
    let payload = PayloadHacerCheckin { commit, changeset };
    let mut ev = Evento::nuevo(
        "hacer_checkin",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!("no se pudo serializar check-in detectado: {e}"))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_hacer_checkin(tx, &payload))?;
    Ok(true)
}

/// Publica en `ops/` el check-in ejecutado desde BranchBoard conservando `tipo` (#105).
pub fn registrar_checkin(
    c: &Connection,
    autor: &AutorTarea<'_>,
    datos: &DatosCheckin<'_>,
    ahora: &str,
    fecha_commit: &str,
) -> Resultado<commits::Commit> {
    let titulo = datos.titulo.trim();
    if titulo.is_empty() {
        return Err(Error::Validacion(
            "El título del envío es obligatorio".into(),
        ));
    }
    validar_tipo_creacion(datos.tipo)?;
    let tarea_id = datos.tarea_id.trim();
    let commit = commits::Commit {
        id: format!("C-{tarea_id}-{}", datos.changeset),
        tarea_id: tarea_id.to_string(),
        hash: datos.changeset.to_string(),
        mensaje: titulo.to_string(),
        descripcion: limpiar_opcional(Some(datos.descripcion.to_string())),
        tipo: Some(datos.tipo),
        autor: normalizar_email(autor.email),
        fecha: fecha_commit.to_string(),
    };
    let payload = PayloadHacerCheckin {
        commit: commit.clone(),
        changeset: datos.changeset,
    };
    let mut ev = Evento::nuevo(
        "hacer_checkin",
        Some(tarea_id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar hacer_checkin: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_hacer_checkin(tx, &payload))?;
    Ok(commit)
}

/// Crea la subtarea comodín `"En espera"` (`SinDefinir`) bajo `padre_id` al detectar
/// cambios sin check-in en una rama con subtareas (#106), publicándola en `ops/`.
pub fn crear_en_espera(
    c: &Connection,
    autor: &AutorTarea<'_>,
    padre_id: &str,
    cambios: usize,
    ahora: &str,
    hoy: &str,
) -> Resultado<Tarea> {
    let padre = db_tareas::obtener(c, padre_id.trim())?;
    let email = normalizar_email(autor.email);
    let id = db_tareas::siguiente_id(c, Some(&padre.id))?;
    let mut espera = Tarea::nueva(&id, "En espera", TipoTarea::SinDefinir, &email, hoy);
    espera.detalles = format!(
        "{cambios} cambio(s) sin enviar hechos directamente en la rama de {}. Crea su rama para guardarlos.",
        padre.id
    );
    espera.estado = EstadoTarea::EnProduccion;
    espera.pendiente_aprobacion = false;
    espera.asignado_a = Some(email.clone());
    espera.tarea_padre_id = Some(padre.id);
    espera.sprint_id = padre.sprint_id;
    espera.backlog_id = padre.backlog_id;

    let mut ev = Evento::nuevo(
        "crear_en_espera",
        Some(&espera.id),
        &email,
        serde_json::to_value(&espera)
            .map_err(|e| Error::Interno(format!("no se pudo serializar crear_en_espera: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_crear_en_espera(tx, &espera))?;
    db_tareas::obtener(c, &espera.id)
}

/// Quita la subtarea temporal `"En espera"` cuando la rama padre vuelve a quedar limpia (#106).
pub fn quitar_en_espera(
    c: &Connection,
    autor: &AutorTarea<'_>,
    espera_id: &str,
    ahora: &str,
) -> Resultado<()> {
    let id = espera_id.trim();
    let payload = PayloadDesasignarTarea {
        id: id.to_string(),
        conservar_estado: false,
    };
    let mut ev = Evento::nuevo(
        "quitar_en_espera",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar quitar_en_espera: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_quitar_en_espera(tx, &payload.id))?;
    Ok(())
}

/// Valida datos y permisos para convertir una subtarea `"En espera"` en subtarea
/// normal con su propia rama (`crear_rama_desde_espera`, #106).
/// Devuelve `(espera, rama_del_padre, asignado_final)`.
pub fn preparar_rama_desde_espera(
    c: &Connection,
    autor_email: &str,
    rol: Rol,
    espera_id: &str,
    titulo: &str,
    tipo: TipoTarea,
) -> Resultado<(Tarea, String, String)> {
    validar_tipo_creacion(tipo)?;
    if titulo.trim().is_empty() {
        return Err(Error::Validacion(
            "El título de la subtarea es obligatorio".into(),
        ));
    }
    let espera = db_tareas::obtener(c, espera_id.trim())?;
    if espera.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            espera.id
        )));
    }
    if espera.tipo != TipoTarea::SinDefinir {
        return Err(Error::Validacion(format!(
            "La tarea {} no está En espera",
            espera.id
        )));
    }
    let padre_id = espera
        .tarea_padre_id
        .as_deref()
        .ok_or_else(|| Error::Validacion("La tarea En espera no tiene padre".into()))?;
    let padre = db_tareas::obtener(c, padre_id)?;
    if padre.eliminada || padre.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea padre {} ya está cerrada o en la Papelera",
            padre.id
        )));
    }
    let rama_padre = padre.rama_asociada.clone().ok_or_else(|| {
        Error::Validacion(format!(
            "La tarea padre {} no tiene rama asociada",
            padre.id
        ))
    })?;

    let yo = normalizar_email(autor_email);
    let dueno = espera
        .asignado_a
        .as_deref()
        .or(padre.asignado_a.as_deref())
        .map(normalizar_email);
    if !rol.es_lider_o_admin() {
        if let Some(ref d) = dueno {
            if d != &yo {
                return Err(Error::SinPermiso);
            }
        }
    }
    Ok((espera, rama_padre, dueno.unwrap_or(yo)))
}

/// Convierte la subtarea `"En espera"` en subtarea normal ya apuntando a su nueva rama (#106).
pub fn convertir_espera_en_subtarea(
    c: &Connection,
    autor: &AutorTarea<'_>,
    datos: &DatosRamaDesdeEspera<'_>,
    ahora: &str,
) -> Resultado<Tarea> {
    let payload = PayloadCrearRamaDesdeEspera {
        id: datos.espera_id.trim().to_string(),
        titulo: datos.titulo.trim().to_string(),
        detalles: datos.detalles.trim().to_string(),
        tipo: datos.tipo,
        asignado_a: normalizar_email(datos.asignado_a),
        rama: validar_ruta_rama_tarea(datos.rama)?,
        ultimo_changeset_visto: datos.ultimo_changeset_visto,
    };
    let mut ev = Evento::nuevo(
        "crear_rama_desde_espera",
        Some(&payload.id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar crear_rama_desde_espera: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_crear_rama_desde_espera(tx, &payload, ahora)
    })?;
    db_tareas::obtener(c, &payload.id)
}

/// Lista los cambios prestados de una tarea o de todo el proyecto si `tarea_id` es `None` (#108).
pub fn listar_cambios_prestados(
    c: &Connection,
    tarea_id: Option<&str>,
) -> Resultado<Vec<commits::CambioPrestado>> {
    match tarea_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => commits::prestamos_de_tarea(c, id),
        None => commits::todos_los_prestamos(c),
    }
}

fn parsear_changeset_hash(hash: Option<&str>) -> Resultado<Option<i64>> {
    let Some(limpio) = hash.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let sin_prefijo = limpio
        .strip_prefix("cs:")
        .or_else(|| limpio.strip_prefix("CS:"))
        .unwrap_or(limpio)
        .trim();
    let cs = sin_prefijo
        .parse::<i64>()
        .map_err(|_| Error::Validacion("El envío indicado no es válido".into()))?;
    if cs <= 0 {
        return Err(Error::Validacion("El envío indicado no es válido".into()));
    }
    Ok(Some(cs))
}

/// Valida si `autor` puede traer cambios desde `origen_id` (`hash` opcional) hacia
/// `destino_id` según las reglas de estado, rol y rama (#108).
pub fn preparar_traer_cambios(
    c: &Connection,
    autor: &AutorTarea<'_>,
    destino_id: &str,
    origen_id: &str,
    hash: Option<&str>,
) -> Resultado<(DestinoYOrigenPrestamo, Option<i64>)> {
    let destino_id = destino_id.trim();
    let origen_id = origen_id.trim();
    if destino_id.is_empty() || origen_id.is_empty() {
        return Err(Error::Validacion(
            "Debes indicar la tarea destino y la tarea origen".into(),
        ));
    }
    if destino_id == origen_id {
        return Err(Error::Validacion(
            "Una tarea no puede traer cambios de sí misma".into(),
        ));
    }
    let cs_puntual = parsear_changeset_hash(hash)?;

    let destino = db_tareas::obtener(c, destino_id)?;
    if destino.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            destino.id
        )));
    }
    if destino.tipo == TipoTarea::SinDefinir {
        return Err(Error::Validacion(
            "No se puede traer cambios: esta tarea todavía tiene cambios sin enviar".into(),
        ));
    }
    match destino.estado {
        EstadoTarea::PorHacer => {
            if destino.asignado_a.is_none() || destino.rama_asociada.is_none() {
                return Err(Error::Validacion(
                    "Solo se pueden traer cambios a una tarea en 'por hacer' que ya tenga rama"
                        .into(),
                ));
            }
        }
        EstadoTarea::EnProduccion => {}
        EstadoTarea::EnRevision => {
            if !autor.rol.es_lider_o_admin() {
                return Err(Error::SinPermiso);
            }
        }
        EstadoTarea::Terminada => {
            return Err(Error::Validacion(
                "No se pueden traer cambios a una tarea terminada".into(),
            ));
        }
    }
    let rama_destino = destino
        .rama_asociada
        .as_deref()
        .map(validar_ruta_rama_tarea)
        .transpose()?
        .ok_or_else(|| Error::Validacion("La tarea destino no tiene rama asignada".into()))?;

    let origen = db_tareas::obtener(c, origen_id)?;
    if origen.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea origen {} está en la Papelera",
            origen.id
        )));
    }
    if origen.tipo == TipoTarea::SinDefinir {
        return Err(Error::Validacion(
            "No se pueden traer cambios desde una subtarea En espera sin guardar".into(),
        ));
    }
    let rama_origen = origen
        .rama_asociada
        .as_deref()
        .map(validar_ruta_rama_tarea)
        .transpose()?
        .ok_or_else(|| Error::Validacion("La tarea origen no tiene rama asignada".into()))?;

    match origen.estado {
        EstadoTarea::Terminada => {
            if origen.tarea_padre_id.as_deref() == Some(destino.id.as_str()) {
                return Err(Error::Validacion(format!(
                    "Los cambios de {} ya entraron a esta rama; usa Unir cambios por recibir",
                    origen.id
                )));
            }
        }
        EstadoTarea::EnRevision => {}
        EstadoTarea::EnProduccion => {
            if commits::de_tarea(c, &origen.id)?.is_empty() {
                return Err(Error::Validacion(
                    "La tarea origen en producción todavía no tiene envíos para traer".into(),
                ));
            }
        }
        EstadoTarea::PorHacer => {
            return Err(Error::Validacion(
                "Solo se pueden traer cambios de tareas terminadas, en revisión o en producción con envíos"
                    .into(),
            ));
        }
    }

    let hash_str = cs_puntual.map(|n| n.to_string());
    if commits::prestamos_vigentes(c, &destino.id)?
        .into_iter()
        .any(|p| p.origen_id == origen.id && p.hash == hash_str)
    {
        return Err(Error::Validacion(
            "Esos cambios ya están vigentes como préstamo en esta tarea".into(),
        ));
    }

    Ok((
        DestinoYOrigenPrestamo {
            destino_id: destino.id,
            origen_id: origen.id,
            rama_destino,
            rama_origen,
        },
        cs_puntual,
    ))
}

/// Publica en `ops/` el préstamo ejecutado en Unity VC (`traer_cambios`, #108).
pub fn registrar_traer_cambios(
    c: &Connection,
    autor: &AutorTarea<'_>,
    datos: &DatosTraerCambios<'_>,
    ahora: &str,
) -> Resultado<commits::CambioPrestado> {
    let destino_id = datos.destino_id.trim();
    let origen_id = datos.origen_id.trim();
    let hash_normalizado = parsear_changeset_hash(datos.hash)?.map(|n| n.to_string());
    let prestamo = commits::CambioPrestado {
        id: format!("CT-{destino_id}-{}", datos.changeset_merge),
        tarea_id: destino_id.to_string(),
        origen_id: origen_id.to_string(),
        hash: hash_normalizado,
        autor: normalizar_email(autor.email),
        fecha: ahora.to_string(),
        archivos: datos.archivos.clone(),
        archivos_tocados: Vec::new(),
        quitado_en: None,
        quitado_por: None,
        changeset_merge: Some(datos.changeset_merge),
        changeset_limpio: None,
    };
    let payload = PayloadTraerCambios {
        prestamo: prestamo.clone(),
        ultimo_changeset_visto: Some(datos.changeset_merge),
    };
    let mut ev = Evento::nuevo(
        "traer_cambios",
        Some(destino_id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar traer_cambios: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_traer_cambios(tx, &payload))?;
    Ok(prestamo)
}

/// Valida si `autor` puede devolver un préstamo vigente mediante merge sustractivo (#108).
/// Devuelve `(prestamo, rama_destino, cs_merge)`.
pub fn preparar_devolver_cambios(
    c: &Connection,
    autor: &AutorTarea<'_>,
    prestamo_id: &str,
) -> Resultado<(commits::CambioPrestado, String, i64)> {
    let prestamo = commits::obtener_prestamo(c, prestamo_id.trim())?;
    if prestamo.quitado_en.is_some() {
        return Err(Error::Validacion(
            "Esos cambios ya se habían devuelto".into(),
        ));
    }
    if !prestamo.archivos_tocados.is_empty() {
        return Err(Error::Validacion(
            "Se modificaron archivos prestados; elimina primero los cambios ajenos antes de devolver el préstamo"
                .into(),
        ));
    }
    let cs_merge = prestamo.changeset_merge.ok_or_else(|| {
        Error::Validacion(
            "El préstamo no tiene envío de unión registrado para devolver en Unity VC".into(),
        )
    })?;
    let rama_destino = validar_destino_para_prestamo(c, autor, &prestamo.tarea_id)?;
    Ok((prestamo, rama_destino, cs_merge))
}

fn puede_operar_prestamo(c: &Connection, autor: &AutorTarea<'_>, destino: &Tarea) -> bool {
    let actor = normalizar_email(autor.email);
    let es_dueno_destino = destino
        .asignado_a
        .as_deref()
        .map(normalizar_email)
        .as_deref()
        == Some(actor.as_str());
    let es_dueno_padre = destino
        .tarea_padre_id
        .as_deref()
        .and_then(|pid| db_tareas::buscar(c, pid).ok().flatten())
        .and_then(|p| p.asignado_a)
        .map(|e| normalizar_email(&e) == actor)
        .unwrap_or(false);

    match destino.estado {
        EstadoTarea::EnRevision => autor.rol.es_lider_o_admin() || es_dueno_padre,
        EstadoTarea::PorHacer | EstadoTarea::EnProduccion => {
            es_dueno_destino || autor.rol.es_lider_o_admin()
        }
        EstadoTarea::Terminada => false,
    }
}

fn validar_destino_para_prestamo(
    c: &Connection,
    autor: &AutorTarea<'_>,
    tarea_id: &str,
) -> Resultado<String> {
    let destino = db_tareas::obtener(c, tarea_id)?;
    if destino.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            destino.id
        )));
    }
    if destino.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            destino.id
        )));
    }
    if !puede_operar_prestamo(c, autor, &destino) {
        return Err(Error::SinPermiso);
    }
    destino
        .rama_asociada
        .as_deref()
        .map(validar_ruta_rama_tarea)
        .transpose()?
        .ok_or_else(|| Error::Validacion("La tarea no tiene rama asociada".into()))
}

/// Normaliza y cruza rutas de cambios (pendientes o de un `cm diff`) contra la
/// lista de archivos prestados, devolviendo sus nombres canónicos ordenados (#109).
pub fn cruzar_archivos_tocados(
    archivos_prestados: &[String],
    candidatos_rutas: &[String],
) -> Vec<String> {
    let normalizar = |r: &str| {
        r.trim()
            .trim_matches('"')
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_lowercase()
    };
    let mut por_norm: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for a in archivos_prestados {
        let norm = normalizar(a);
        if !norm.is_empty() {
            por_norm.entry(norm).or_insert_with(|| a.clone());
        }
    }
    let mut tocados = std::collections::BTreeSet::new();
    for c in candidatos_rutas {
        let norm = normalizar(c);
        if let Some(canon) = por_norm.get(&norm) {
            tocados.insert(canon.clone());
        }
    }
    tocados.into_iter().collect()
}

/// Actualiza `archivos_tocados` de los préstamos vigentes de `tarea_id` (#109)
/// cruzando cambios pendientes del workspace (si está en la rama) y diffs de
/// check-ins posteriores al merge/última limpieza. Devuelve `true` si cambió algo.
pub fn actualizar_tocados_de_prestamos(
    c: &Connection,
    tarea_id: &str,
    rutas_pendientes_en_rama: Option<&[String]>,
    diffs_commits: &[(i64, Vec<String>)],
) -> Resultado<bool> {
    let prestamos = commits::prestamos_vigentes(c, tarea_id)?;
    let mut hubo_cambios = false;
    for p in prestamos {
        let piso = p
            .changeset_limpio
            .into_iter()
            .chain(p.changeset_merge)
            .max()
            .unwrap_or(0);

        let mut candidatos: Vec<String> = Vec::new();
        for (cs, rutas) in diffs_commits {
            if *cs > piso {
                candidatos.extend(rutas.iter().cloned());
            }
        }
        if let Some(pendientes) = rutas_pendientes_en_rama {
            candidatos.extend(pendientes.iter().cloned());
        }

        let mut nuevos = cruzar_archivos_tocados(&p.archivos, &candidatos);
        if rutas_pendientes_en_rama.is_none() && !p.archivos_tocados.is_empty() {
            let mut conjunto: std::collections::BTreeSet<String> =
                p.archivos_tocados.iter().cloned().collect();
            conjunto.extend(nuevos);
            nuevos = conjunto.into_iter().collect();
        }

        if nuevos != p.archivos_tocados {
            commits::marcar_tocados(c, &p.id, &nuevos)?;
            hubo_cambios = true;
        }
    }
    Ok(hubo_cambios)
}

/// Valida si `autor` puede eliminar cambios ajenos modificados en `prestamo_id` (#109).
/// Devuelve `(prestamo, rama_destino, cs_merge)`.
pub fn preparar_eliminar_cambios_ajenos(
    c: &Connection,
    autor: &AutorTarea<'_>,
    prestamo_id: &str,
) -> Resultado<(commits::CambioPrestado, String, i64)> {
    let prestamo = commits::obtener_prestamo(c, prestamo_id.trim())?;
    if prestamo.quitado_en.is_some() {
        return Err(Error::Validacion(
            "Esos cambios ya se habían devuelto".into(),
        ));
    }
    if prestamo.archivos_tocados.is_empty() {
        return Err(Error::Validacion(
            "No hay cambios ajenos tocados que eliminar en este préstamo".into(),
        ));
    }
    let cs_merge = prestamo.changeset_merge.ok_or_else(|| {
        Error::Validacion("El préstamo no tiene envío de unión registrado".into())
    })?;
    let rama_destino = validar_destino_para_prestamo(c, autor, &prestamo.tarea_id)?;
    Ok((prestamo, rama_destino, cs_merge))
}

/// Limpia `archivos_tocados`, registra `changeset_limpio` y publica el evento
/// `eliminar_cambios_ajenos` en `ops/` (#109).
pub fn registrar_eliminar_cambios_ajenos(
    c: &Connection,
    autor: &AutorTarea<'_>,
    prestamo_id: &str,
    changeset_limpio: Option<i64>,
    ahora: &str,
) -> Resultado<commits::CambioPrestado> {
    let prestamo = commits::obtener_prestamo(c, prestamo_id.trim())?;
    let payload = PayloadEliminarCambiosAjenos {
        prestamo_id: prestamo.id.clone(),
        changeset_limpio,
    };
    let mut ev = Evento::nuevo(
        "eliminar_cambios_ajenos",
        Some(&prestamo.tarea_id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar eliminar_cambios_ajenos: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_eliminar_cambios_ajenos(tx, &payload))?;
    commits::obtener_prestamo(c, &prestamo.id)
}

/// Marca como devuelto en SQLite y publica `devolver_cambios_prestados` en `ops/`
/// conservando la fila como historial (`quitado_en`, `quitado_por`, #108).
pub fn registrar_devolver_cambios(
    c: &Connection,
    autor: &AutorTarea<'_>,
    prestamo_id: &str,
    ahora: &str,
) -> Resultado<commits::CambioPrestado> {
    let prestamo = commits::obtener_prestamo(c, prestamo_id.trim())?;
    let payload = PayloadDevolverCambios {
        prestamo_id: prestamo.id.clone(),
        quitado_en: ahora.to_string(),
        quitado_por: normalizar_email(autor.email),
    };
    let mut ev = Evento::nuevo(
        "devolver_cambios_prestados",
        Some(&prestamo.tarea_id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload).map_err(|e| {
            Error::Interno(format!(
                "no se pudo serializar devolver_cambios_prestados: {e}"
            ))
        })?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| aplicar_devolver_cambios(tx, &payload))?;
    commits::obtener_prestamo(c, &prestamo.id)
}

/// Filtra cambios menores automáticos de Unity (ej. `.meta`) para no disparar
/// falsas alertas al detectar ediciones en una rama ajena (#111).
pub fn cambios_significativos(rutas: &[String]) -> Vec<String> {
    let mut significativos = std::collections::BTreeSet::new();
    for r in rutas {
        let limpia = r
            .trim()
            .trim_matches('"')
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();
        if !limpia.is_empty() && !limpia.to_ascii_lowercase().ends_with(".meta") {
            significativos.insert(limpia);
        }
    }
    significativos.into_iter().collect()
}

/// Evalúa si el workspace actual apunta a `main`, `dev` o una rama que no es de las
/// tareas asignadas al usuario y registra cambios significativos sin check-in o un
/// check-in reciente del propio usuario (#111). No modifica ni deshace nada.
pub fn evaluar_alerta_rama_ajena(
    todas: &[Tarea],
    usuario_email: &str,
    rama_actual: &str,
    pendientes_ws: &[String],
    commits_recientes_propios: &[String],
) -> Option<AlertaRamaAjena> {
    let rama = rama_actual.trim().trim_end_matches('/');
    if rama.is_empty() {
        return None;
    }
    let yo = normalizar_email(usuario_email);
    if yo.is_empty() {
        return None;
    }

    let mut candidatos = Vec::with_capacity(pendientes_ws.len() + commits_recientes_propios.len());
    candidatos.extend(pendientes_ws.iter().cloned());
    candidatos.extend(commits_recientes_propios.iter().cloned());
    let archivos = cambios_significativos(&candidatos);
    if archivos.is_empty() {
        return None;
    }

    let activa_en_rama = todas.iter().find(|t| {
        !t.eliminada
            && t.rama_asociada
                .as_deref()
                .map(|r| r.trim().trim_end_matches('/').eq_ignore_ascii_case(rama))
                .unwrap_or(false)
    });

    if let Some(t) = activa_en_rama {
        if t.estado != EstadoTarea::Terminada {
            let es_mia =
                t.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(yo.as_str());
            if es_mia {
                return None;
            }
            // Si es rama padre contenedora sin asignar donde el usuario trabaja una subtarea
            // y son solo cambios locales sin check-in, el flujo "En espera" (#106) los recoge.
            if t.asignado_a.is_none() && commits_recientes_propios.is_empty() {
                let tiene_subtarea_mia = todas.iter().any(|h| {
                    !h.eliminada
                        && h.tarea_padre_id.as_deref() == Some(t.id.as_str())
                        && h.tipo != TipoTarea::SinDefinir
                        && h.asignado_a.as_deref().map(normalizar_email).as_deref()
                            == Some(yo.as_str())
                });
                if tiene_subtarea_mia {
                    return None;
                }
            }
        }
    }

    let sugerida = [
        EstadoTarea::EnProduccion,
        EstadoTarea::PorHacer,
        EstadoTarea::EnRevision,
    ]
    .into_iter()
    .find_map(|est| {
        todas.iter().find(|t| {
            !t.eliminada
                && t.estado == est
                && t.rama_asociada.is_some()
                && t.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(yo.as_str())
        })
    });

    let rama_sugerida = sugerida.and_then(|t| t.rama_asociada.clone());
    let tarea_sugerida_id = sugerida.map(|t| t.id.clone());
    let tarea_ajena_id = activa_en_rama.map(|t| t.id.clone());
    let dueno_rama = activa_en_rama.and_then(|t| t.asignado_a.clone());

    let terminada_mia = activa_en_rama.is_some_and(|t| {
        t.estado == EstadoTarea::Terminada
            && t.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(yo.as_str())
    });
    let donde = match tarea_ajena_id {
        Some(ref tid) if terminada_mia => {
            format!("la rama de la tarea {tid}, que ya está terminada")
        }
        Some(ref tid) => format!("la rama de la tarea {tid}, que no te pertenece"),
        None => format!("{rama}, que no pertenece a ninguna de tus tareas"),
    };
    let recomendacion = match rama_sugerida {
        Some(ref r) => format!(" Cambia a tu rama asignada {r} antes de continuar."),
        None => String::new(),
    };
    let mensaje = format!("Estás haciendo cambios en {donde}.{recomendacion}");

    Some(AlertaRamaAjena {
        rama_actual: rama.to_string(),
        tarea_ajena_id,
        dueno_rama,
        rama_sugerida,
        tarea_sugerida_id,
        archivos,
        mensaje,
    })
}

/// Elige el revisor de una tarea en revisión (`asignar_revision`, #107): Líder o
/// Administrador mientras no tenga revisor; solo el Administrador si ya tiene.
/// Notifica al revisor (`revision_asignada`, #6).
pub fn asignar_revision(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    revisor: &str,
    ahora: &str,
) -> Resultado<Tarea> {
    let id = id.trim();
    let payload = PayloadAsignarRevision {
        id: id.to_string(),
        revisor: normalizar_email(revisor),
    };
    let mut ev = Evento::nuevo(
        "asignar_revision",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar asignar_revision: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_asignar_revision(tx, Some(autor.rol), &payload, ahora)
    })?;
    db_tareas::obtener(c, id)
}

/// Valida que `autor` pueda autorizar el merge de `id` y dice qué rama va hacia
/// cuál (#107), **antes de tocar el servidor**: tarea en revisión (o en
/// producción si es un Líder/Administrador sobre su propia tarea), aprobada,
/// con rama, con todas sus subtareas terminadas y sin cambios prestados sin
/// devolver. El destino es la rama del padre, o `/main/dev` si no tiene.
pub fn plan_de_autorizacion(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
) -> Resultado<PlanMerge> {
    let tarea = db_tareas::obtener(c, id.trim())?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.pendiente_aprobacion {
        return Err(Error::Validacion(format!(
            "La tarea {} sigue pendiente de aprobación",
            tarea.id
        )));
    }
    if let Some(ref cd) = tarea.cambios_directos {
        if cd.pendiente() {
            return Err(Error::Validacion(format!(
                "Los cambios de {} siguen en {}: trasládalos a una rama antes de autorizar la unión",
                tarea.id, cd.rama
            )));
        }
    }
    exigir_revisor(c, autor.email, Some(autor.rol), &tarea)?;

    let es_suya = tarea.asignado_a.as_deref() == Some(normalizar_email(autor.email).as_str());
    let merge_directo =
        tarea.estado == EstadoTarea::EnProduccion && es_suya && autor.rol.es_lider_o_admin();
    match tarea.estado {
        EstadoTarea::EnRevision => {}
        EstadoTarea::EnProduccion if merge_directo => {}
        EstadoTarea::Terminada => {
            return Err(Error::Validacion(format!(
                "La tarea {} ya está terminada",
                tarea.id
            )))
        }
        _ => {
            return Err(Error::Validacion(format!(
                "La tarea {} no está en revisión (está en '{}')",
                tarea.id,
                tarea.estado.como_texto()
            )))
        }
    }

    let descendientes = descendientes_activos(c, &tarea.id)?;
    let abiertas: Vec<&str> = descendientes
        .iter()
        .filter(|h| h.estado != EstadoTarea::Terminada)
        .map(|h| h.id.as_str())
        .collect();
    if !abiertas.is_empty() {
        return Err(Error::Validacion(format!(
            "No se puede unir {}: todavía tiene subtareas sin terminar: {}",
            tarea.id,
            abiertas.join(", ")
        )));
    }
    let mut ids_subarbol = vec![tarea.id.clone()];
    ids_subarbol.extend(descendientes.iter().map(|d| d.id.clone()));
    let prestamos = prestamos_vigentes_origenes(c, &ids_subarbol)?;
    if !prestamos.is_empty() {
        return Err(Error::Validacion(format!(
            "Antes de unir {}, devuelve los cambios prestados de {}",
            tarea.id,
            prestamos.join(", ")
        )));
    }

    let origen = tarea.rama_asociada.clone().ok_or_else(|| {
        Error::Validacion(format!(
            "La tarea {} no tiene rama en Unity VC; no hay nada que unir",
            tarea.id
        ))
    })?;
    let destino = match &tarea.tarea_padre_id {
        Some(pid) => db_tareas::obtener(c, pid)?.rama_asociada.ok_or_else(|| {
            Error::Validacion(format!(
                "La tarea padre {pid} no tiene rama en Unity VC; no se puede unir {} hacia ella",
                tarea.id
            ))
        })?,
        None => crate::ramas::RAMA_DEV.to_string(),
    };
    Ok(PlanMerge {
        tarea,
        origen,
        destino,
        merge_directo,
    })
}

/// Deja `id` como `terminada` después de un merge hecho en el servidor
/// (`autorizar_merge`, #107), emitiendo el evento en `ops/`.
pub fn registrar_merge_autorizado(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    destino: &str,
    changeset: Option<i64>,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let id = id.trim();
    let payload = PayloadAutorizarMerge {
        id: id.to_string(),
        destino: destino.to_string(),
        changeset,
        fecha_completada: fecha_de_iso_en_zona(ahora, &chrono::Local),
    };
    let mut ev = Evento::nuevo(
        "autorizar_merge",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar autorizar_merge: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_autorizar_merge(tx, autor.email, Some(autor.rol), &payload, ahora)
    })?;
    db_tareas::listar(c)
}

/// Rechaza una revisión (`rechazar_revision`, #107): la tarea y sus subtareas
/// vuelven a `'en producción'`, queda `motivo_rechazo` y se notifica al
/// responsable (`tarea_rechazada`, #2). Sigue en la misma rama.
pub fn rechazar_revision(
    c: &Connection,
    autor: &AutorTarea<'_>,
    id: &str,
    motivo: &str,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let id = id.trim();
    let payload = PayloadRechazarRevision {
        id: id.to_string(),
        motivo: motivo.trim().to_string(),
    };
    let mut ev = Evento::nuevo(
        "rechazar_revision",
        Some(id),
        &normalizar_email(autor.email),
        serde_json::to_value(&payload)
            .map_err(|e| Error::Interno(format!("no se pudo serializar rechazar_revision: {e}")))?,
    );
    ev.timestamp = ahora.to_string();
    eventos::publicar(c, &ev, |tx| {
        aplicar_rechazar_revision(tx, autor.email, Some(autor.rol), &payload, ahora)
    })?;
    db_tareas::listar(c)
}

/// Quién puede autorizar o rechazar la revisión de `tarea` (#107): un Líder o
/// Administrador y, si es una subtarea, quien tiene a cargo su tarea padre.
/// Sin rol conocido (evento de otra máquina sin firma) se deja pasar.
fn exigir_revisor(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    tarea: &Tarea,
) -> Resultado<()> {
    let Some(rol) = rol_conocido else {
        return Ok(());
    };
    if rol.es_lider_o_admin() {
        return Ok(());
    }
    if let Some(pid) = &tarea.tarea_padre_id {
        let padre = db_tareas::obtener(c, pid)?;
        if padre.asignado_a.as_deref() == Some(normalizar_email(autor_email).as_str()) {
            return Ok(());
        }
    }
    Err(Error::SinPermiso)
}

fn aplicar_crear_tarea(
    c: &Connection,
    tarea: &Tarea,
    ahora: &str,
    notificar_pendiente: bool,
) -> Resultado<()> {
    validar_tipo_creacion(tarea.tipo)?;
    if tarea.estado != EstadoTarea::PorHacer {
        return Err(Error::Validacion(
            "Una tarea nueva debe nacer en 'por hacer'".into(),
        ));
    }
    if let Some(ref pid) = tarea.tarea_padre_id {
        validar_padre(c, pid)?;
    }
    db_tareas::insertar(c, tarea)?;
    if notificar_pendiente && tarea.pendiente_aprobacion {
        emitir_a_roles_si_falta(c, &[Rol::Lider, Rol::Administrador], |correo| {
            Notificacion {
                id: format!("noti_apr_pend_{}_{}_{}", tarea.id, correo, ahora),
                tipo: TipoNotificacion::AprobacionTarea,
                para: correo.to_string(),
                titulo: "Tarea pendiente de aprobación".into(),
                cuerpo: format!(
                    "\"{}\" ({}) fue creada por {} y espera tu aprobación.",
                    tarea.titulo, tarea.id, tarea.creado_por
                ),
                leida: false,
                fecha: ahora.to_string(),
                tarea_id: Some(tarea.id.clone()),
                accionable: true,
            }
        })?;
    }
    Ok(())
}

fn aplicar_crear_tarea_con_subtareas(
    c: &Connection,
    payload: &PayloadTareaConSubtareas,
    ahora: &str,
) -> Resultado<()> {
    aplicar_crear_tarea(c, &payload.tarea, ahora, true)?;
    for st in &payload.subtareas {
        if st.tarea_padre_id.as_deref() != Some(payload.tarea.id.as_str()) {
            return Err(Error::Validacion(format!(
                "La subtarea {} no apunta a la tarea raíz {}",
                st.id, payload.tarea.id
            )));
        }
        aplicar_crear_tarea(c, st, ahora, false)?;
    }
    Ok(())
}

/// El rol de `email` en la tabla `usuarios` (copia de `miembros` del servidor, #241), si está.
pub(crate) fn rol_de(c: &Connection, email: &str) -> Resultado<Option<Rol>> {
    Ok(usuarios::buscar(c, &normalizar_email(email))?.map(|u| u.rol))
}

fn aplicar_cambios_en_fila(tarea: &mut Tarea, c_edit: &CambiosTarea) -> Resultado<()> {
    if let Some(ref titulo) = c_edit.titulo {
        let limpio = titulo.trim();
        if limpio.is_empty() {
            return Err(Error::Validacion("El título es obligatorio".into()));
        }
        tarea.titulo = limpio.to_string();
    }
    if let Some(ref detalles) = c_edit.detalles {
        tarea.detalles = detalles.trim().to_string();
    }
    if let Some(tipo) = c_edit.tipo {
        validar_tipo_creacion(tipo)?;
        tarea.tipo = tipo;
    }
    if let Some(ref nuevo_sprint) = c_edit.sprint_id {
        let nuevo = limpiar_opcional(nuevo_sprint.clone());
        if let (Some(ref actual), Some(ref destino)) = (&tarea.sprint_id, &nuevo) {
            if actual != destino {
                return Err(Error::Validacion(
                    "La tarea ya está en otro sprint; primero hay que quitarla de ese".into(),
                ));
            }
        }
        tarea.sprint_id = nuevo;
    }
    if let Some(ref nuevo_backlog) = c_edit.backlog_id {
        let nuevo = limpiar_opcional(nuevo_backlog.clone());
        if let (Some(ref actual), Some(ref destino)) = (&tarea.backlog_id, &nuevo) {
            if actual != destino {
                return Err(Error::Validacion(
                    "La tarea ya está en otro backlog; primero hay que quitarla de ese".into(),
                ));
            }
        }
        tarea.backlog_id = nuevo;
    }
    if let Some(con_fecha) = c_edit.con_fecha {
        tarea.con_fecha = con_fecha;
        if !con_fecha {
            tarea.fecha_limite = None;
        }
    }
    if let Some(ref fecha_limite) = c_edit.fecha_limite {
        tarea.fecha_limite = if tarea.con_fecha {
            limpiar_opcional(fecha_limite.clone())
        } else {
            None
        };
    }
    Ok(())
}

fn aplicar_editar_tarea(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadEditarTarea,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede editar",
            tarea.id
        )));
    }

    let autor_email = normalizar_email(autor_email);
    let es_creador_pendiente =
        tarea.pendiente_aprobacion && normalizar_email(&tarea.creado_por) == autor_email;
    let es_lider_o_admin = rol_conocido.is_some_and(|r| r.es_lider_o_admin());
    if !es_lider_o_admin && !es_creador_pendiente {
        return Err(Error::SinPermiso);
    }

    aplicar_cambios_en_fila(&mut tarea, &payload.cambios)?;
    db_tareas::actualizar(c, &tarea)
}

fn aplicar_mover_tarea(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadMoverTarea,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    let destino = db_tareas::obtener(c, &payload.padre_id)?;
    let es_creador_pendiente = tarea.pendiente_aprobacion
        && normalizar_email(&tarea.creado_por) == normalizar_email(autor_email);
    if !rol_conocido.is_some_and(|r| r.es_lider_o_admin()) && !es_creador_pendiente {
        return Err(Error::SinPermiso);
    }
    validar_movimiento(c, &tarea, &destino)?;

    let padre_anterior = tarea.tarea_padre_id.replace(destino.id);
    db_tareas::actualizar(c, &tarea)?;
    // La que la recibe no cambia de estado (entra una "por hacer"), como al crear una subtarea.
    recalcular_padres(c, padre_anterior)
}

/// Aplica un evento de tareas recibido desde `ops/` (`eventos/lectura.rs` y
/// `eventos/snapshot.rs`).
pub fn aplicar_evento(c: &Connection, evento: &Evento) -> Resultado<()> {
    match evento.tipo.as_str() {
        "crear_tarea" => {
            let mut tarea: Tarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("crear_tarea inválido: {e}")))?;
            tarea.creado_por = normalizar_email(&evento.usuario);
            if let Some(rol) = rol_de(c, &evento.usuario)? {
                tarea.pendiente_aprobacion = !rol.es_lider_o_admin();
            }
            aplicar_crear_tarea(c, &tarea, &evento.timestamp, true)
        }
        "crear_tarea_con_subtareas" => {
            let mut payload: PayloadTareaConSubtareas =
                serde_json::from_value(evento.payload.clone()).map_err(|e| {
                    Error::Validacion(format!("crear_tarea_con_subtareas inválido: {e}"))
                })?;
            let autor = normalizar_email(&evento.usuario);
            let rol = rol_de(c, &evento.usuario)?;
            payload.tarea.creado_por = autor.clone();
            if let Some(r) = rol {
                payload.tarea.pendiente_aprobacion = !r.es_lider_o_admin();
            }
            for st in &mut payload.subtareas {
                st.creado_por = autor.clone();
                if let Some(r) = rol {
                    st.pendiente_aprobacion = !r.es_lider_o_admin();
                }
            }
            aplicar_crear_tarea_con_subtareas(c, &payload, &evento.timestamp)
        }
        "editar_tarea" => {
            let payload: PayloadEditarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("editar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_editar_tarea(c, &evento.usuario, rol, &payload)
        }
        "mover_tarea" => {
            let payload: PayloadMoverTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("mover_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_mover_tarea(c, &evento.usuario, rol, &payload)
        }
        "tomar_tarea" => {
            let payload: PayloadTomarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("tomar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_tomar_tarea(c, &evento.usuario, rol, &payload, &evento.timestamp)
        }
        "asignar_tarea" => {
            let payload: PayloadTomarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("asignar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_asignar_tarea(c, &evento.usuario, rol, &payload, &evento.timestamp)
        }
        "desasignar_tarea" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("desasignar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_desasignar_tarea(c, rol, &payload)
        }
        "cambiar_estado" => {
            let payload: PayloadCambiarEstado = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("cambiar_estado inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_cambiar_estado(c, &evento.usuario, rol, &payload, &evento.timestamp)?;
            Ok(())
        }
        "borrar_progreso" => {
            let payload: PayloadBorrarProgreso = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("borrar_progreso inválido: {e}")))?;
            aplicar_borrar_progreso(c, &payload)
        }
        "reabrir_tarea" => {
            let payload: PayloadReabrirTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("reabrir_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_reabrir_tarea(c, rol, &payload, &evento.timestamp)
        }
        "aprobar_tarea" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("aprobar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_aprobar_tareas(c, rol, &[payload.id])
        }
        "aprobar_tareas" => {
            let payload: PayloadAprobarTareas = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("aprobar_tareas inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_aprobar_tareas(c, rol, &payload.ids)
        }
        "editar_y_aprobar_tarea" => {
            let payload: PayloadEditarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("editar_y_aprobar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_editar_y_aprobar_tarea(c, rol, &payload, &evento.timestamp)
        }
        "advertir_tarea_pendiente" => {
            let payload: PayloadAdvertirTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| {
                    Error::Validacion(format!("advertir_tarea_pendiente inválido: {e}"))
                })?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_advertir_tarea_pendiente(c, rol, &payload, &evento.timestamp)
        }
        "proponer_edicion" => {
            let payload: PayloadProponerEdicion = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("proponer_edicion inválido: {e}")))?;
            aplicar_proponer_edicion(c, &evento.usuario, &payload, &evento.timestamp)
        }
        "aprobar_modificacion" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("aprobar_modificacion inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_aprobar_modificaciones(c, rol, &[payload.id])
        }
        "aprobar_modificaciones" => {
            let payload: PayloadAprobarTareas = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("aprobar_modificaciones inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_aprobar_modificaciones(c, rol, &payload.ids)
        }
        "rechazar_modificacion" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("rechazar_modificacion inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_rechazar_modificacion(c, rol, &payload.id)
        }
        "eliminar_tarea" => {
            let payload: PayloadEliminarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("eliminar_tarea inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            exigir_lider_o_admin(rol)?;
            aplicar_eliminar_tarea(c, rol, &evento.usuario, &payload, &evento.timestamp)?;
            Ok(())
        }
        "eliminar_tarea_propia" => {
            let payload: PayloadEliminarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("eliminar_tarea_propia inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            let tarea = db_tareas::obtener(c, &payload.id)?;
            if normalizar_email(&tarea.creado_por) != normalizar_email(&evento.usuario) {
                return Err(Error::SinPermiso);
            }
            aplicar_eliminar_tarea(c, rol, &evento.usuario, &payload, &evento.timestamp)?;
            Ok(())
        }
        "restaurar_tarea" => {
            let payload: PayloadRestaurarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("restaurar_tarea inválido: {e}")))?;
            aplicar_restaurar_tarea(c, rol_de(c, &evento.usuario)?, &payload.id)?;
            Ok(())
        }
        "eliminar_definitivamente" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| {
                    Error::Validacion(format!("eliminar_definitivamente inválido: {e}"))
                })?;
            let rol = rol_de(c, &evento.usuario)?;
            exigir_lider_o_admin(rol)?;
            aplicar_eliminar_definitivamente(c, None, &payload.id)?;
            Ok(())
        }
        "eliminar_definitivamente_propia" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| {
                    Error::Validacion(format!("eliminar_definitivamente_propia inválido: {e}"))
                })?;
            aplicar_eliminar_definitivamente(c, Some(&evento.usuario), &payload.id)?;
            Ok(())
        }
        "hacer_checkin" => {
            let payload: PayloadHacerCheckin = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("hacer_checkin inválido: {e}")))?;
            aplicar_hacer_checkin(c, &payload)
        }
        "crear_en_espera" => {
            let tarea: Tarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("crear_en_espera inválido: {e}")))?;
            aplicar_crear_en_espera(c, &tarea)
        }
        "quitar_en_espera" => {
            let payload: PayloadDesasignarTarea = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("quitar_en_espera inválido: {e}")))?;
            aplicar_quitar_en_espera(c, &payload.id)
        }
        "crear_rama_desde_espera" => {
            let payload: PayloadCrearRamaDesdeEspera =
                serde_json::from_value(evento.payload.clone()).map_err(|e| {
                    Error::Validacion(format!("crear_rama_desde_espera inválido: {e}"))
                })?;
            aplicar_crear_rama_desde_espera(c, &payload, &evento.timestamp)
        }
        "traer_cambios" => {
            let payload: PayloadTraerCambios = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("traer_cambios inválido: {e}")))?;
            aplicar_traer_cambios(c, &payload)
        }
        "devolver_cambios_prestados" => {
            let payload: PayloadDevolverCambios = serde_json::from_value(evento.payload.clone())
                .map_err(|e| {
                    Error::Validacion(format!("devolver_cambios_prestados inválido: {e}"))
                })?;
            aplicar_devolver_cambios(c, &payload)
        }
        "eliminar_cambios_ajenos" => {
            let payload: PayloadEliminarCambiosAjenos =
                serde_json::from_value(evento.payload.clone()).map_err(|e| {
                    Error::Validacion(format!("eliminar_cambios_ajenos inválido: {e}"))
                })?;
            aplicar_eliminar_cambios_ajenos(c, &payload)
        }
        "tarea_cerrada_por_deteccion" => {
            let payload: PayloadTareaCerradaDeteccion =
                serde_json::from_value(evento.payload.clone()).map_err(|e| {
                    Error::Validacion(format!("tarea_cerrada_por_deteccion inválido: {e}"))
                })?;
            aplicar_cerrar_por_deteccion(c, &payload.id, &payload.fecha_completada)
        }
        "asignar_revision" => {
            let payload: PayloadAsignarRevision = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("asignar_revision inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_asignar_revision(c, rol, &payload, &evento.timestamp)
        }
        "autorizar_merge" => {
            let payload: PayloadAutorizarMerge = serde_json::from_value(evento.payload.clone())
                .map_err(|e| Error::Validacion(format!("autorizar_merge inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_autorizar_merge(c, &evento.usuario, rol, &payload, &evento.timestamp)
        }
        "rechazar_revision" => {
            let payload: PayloadRechazarRevision =
                serde_json::from_value(evento.payload.clone())
                    .map_err(|e| Error::Validacion(format!("rechazar_revision inválido: {e}")))?;
            let rol = rol_de(c, &evento.usuario)?;
            aplicar_rechazar_revision(c, &evento.usuario, rol, &payload, &evento.timestamp)
        }
        otro => Err(Error::Validacion(format!(
            "tipo de evento de tarea no soportado: {otro}"
        ))),
    }
}

fn validar_ruta_rama_tarea(rama: &str) -> Resultado<String> {
    let limpia = rama.trim().trim_end_matches('/');
    if !limpia.starts_with(&format!("{}/", crate::ramas::RAMA_DEV))
        || crate::ramas::niveles(limpia) > crate::ramas::MAX_NIVELES
    {
        return Err(Error::Validacion(format!(
            "La rama {limpia} no es una rama de tarea válida"
        )));
    }
    Ok(limpia.to_string())
}

fn aplicar_ramas_ancestros(c: &Connection, ancestros: &[RamaAncestro]) -> Resultado<()> {
    for anc in ancestros {
        let rama_anc = validar_ruta_rama_tarea(&anc.rama_asociada)?;
        let mut fila_anc = db_tareas::obtener(c, &anc.id)?;
        if fila_anc.eliminada {
            return Err(Error::Validacion(format!(
                "La tarea padre {} está en la Papelera",
                fila_anc.id
            )));
        }
        if fila_anc.rama_asociada.is_none() {
            fila_anc.rama_asociada = Some(rama_anc);
            fila_anc.modo_trabajo = Some(MODO_RAMA.to_string());
            if fila_anc.ultimo_changeset_visto.is_none() {
                fila_anc.ultimo_changeset_visto = anc.ultimo_changeset_visto;
            }
            db_tareas::actualizar(c, &fila_anc)?;
        }
    }
    Ok(())
}

fn aplicar_tomar_tarea(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadTomarTarea,
    ahora: &str,
) -> Resultado<()> {
    let autor = normalizar_email(autor_email);
    if normalizar_email(&payload.asignado_a) != autor {
        return Err(Error::Validacion(
            "El responsable de tomar_tarea no coincide con quien emite el evento".into(),
        ));
    }
    let rama = validar_ruta_rama_tarea(&payload.rama_asociada)?;

    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede tomar",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::PorHacer || tarea.asignado_a.is_some() {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está asignada o no está por hacer",
            tarea.id
        )));
    }
    if rol_conocido == Some(Rol::ColaboradorExterno) && !es_tarea_individual(c, &tarea)? {
        return Err(Error::Validacion(
            "Solo puedes tomar tareas individuales".into(),
        ));
    }

    aplicar_ramas_ancestros(c, &payload.ramas_ancestros)?;

    tarea.asignado_a = Some(autor);
    tarea.modo_trabajo = Some(MODO_RAMA.to_string());
    tarea.rama_asociada = Some(rama);
    tarea.actividad_desde = Some(ahora.to_string());
    if tarea.ultimo_changeset_visto.is_none() {
        tarea.ultimo_changeset_visto = payload.ultimo_changeset_visto;
    }
    db_tareas::actualizar(c, &tarea)
}

fn aplicar_asignar_tarea(
    c: &Connection,
    _autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadTomarTarea,
    ahora: &str,
) -> Resultado<()> {
    if let Some(rol) = rol_conocido {
        if !matches!(rol, Rol::Lider | Rol::Administrador) {
            return Err(Error::Validacion(
                "Solo un Líder o Administrador puede asignar tareas".into(),
            ));
        }
    }
    let rama = validar_ruta_rama_tarea(&payload.rama_asociada)?;
    let dest = normalizar_email(&payload.asignado_a);
    let usuario = usuarios::buscar(c, &dest)?
        .ok_or_else(|| Error::Validacion(format!("El usuario {dest} no existe en el proyecto")))?;

    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede asignar",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if db_tareas::hijas(c, &tarea.id)?.iter().any(|h| !h.eliminada) {
        return Err(Error::Validacion(
            "No se puede asignar una tarea que tiene subtareas".into(),
        ));
    }
    if usuario.rol == Rol::ColaboradorExterno && !es_tarea_individual(c, &tarea)? {
        return Err(Error::Validacion(
            "Un colaborador externo solo puede recibir tareas individuales".into(),
        ));
    }

    aplicar_ramas_ancestros(c, &payload.ramas_ancestros)?;

    tarea.asignado_a = Some(dest.clone());
    tarea.actividad_desde = Some(ahora.to_string());
    if tarea.rama_asociada.is_none() {
        tarea.rama_asociada = Some(rama);
        tarea.modo_trabajo = Some(MODO_RAMA.to_string());
        if tarea.ultimo_changeset_visto.is_none() {
            tarea.ultimo_changeset_visto = payload.ultimo_changeset_visto;
        }
    }
    db_tareas::actualizar(c, &tarea)?;

    emitir_si_falta(
        c,
        &Notificacion {
            id: format!("noti_asignar_{}_{}_{}", tarea.id, dest, ahora),
            tipo: TipoNotificacion::TareaAsignada,
            para: dest,
            titulo: "Tarea asignada".into(),
            cuerpo: format!("Se te asignó la tarea {}", tarea.id),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id),
            accionable: false,
        },
    )
}

fn aplicar_desasignar_tarea(
    c: &Connection,
    rol_conocido: Option<Rol>,
    payload: &PayloadDesasignarTarea,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede soltar",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            tarea.id
        )));
    }
    if payload.conservar_estado {
        // Solo se quita el responsable: estado, rama y check-ins quedan como estaban.
        if !rol_conocido.is_some_and(Rol::es_lider_o_admin) {
            return Err(Error::Validacion(
                "Solo un Líder o Administrador puede dejar una tarea sin responsable".into(),
            ));
        }
        tarea.asignado_a = None;
        return db_tareas::actualizar(c, &tarea);
    }
    if !commits::de_tarea(c, &tarea.id)?.is_empty() {
        return Err(Error::Validacion(format!(
            "No se puede soltar la tarea {} porque ya tiene envíos",
            tarea.id
        )));
    }
    let descendientes = descendientes_activos(c, &tarea.id)?;
    for sub in &descendientes {
        if !commits::de_tarea(c, &sub.id)?.is_empty() {
            return Err(Error::Validacion(format!(
                "No se puede soltar la tarea {} porque la subtarea {} ya tiene envíos",
                tarea.id, sub.id
            )));
        }
    }

    tarea.asignado_a = None;
    tarea.estado = EstadoTarea::PorHacer;
    tarea.actividad_desde = None;
    db_tareas::actualizar(c, &tarea)?;

    for mut sub in descendientes {
        sub.asignado_a = None;
        sub.estado = EstadoTarea::PorHacer;
        sub.actividad_desde = None;
        db_tareas::actualizar(c, &sub)?;
    }
    recalcular_padres(c, tarea.tarea_padre_id)?;
    Ok(())
}

/// Recalcula el estado de la cadena de padres desde `padre_id` hacia la raíz (#99).
/// - "terminada" es final: no se vuelve a derivar.
/// - Todas en "por hacer" -> "por hacer" (salvo que el padre tenga commits -> "en producción").
/// - Alguna en "por hacer" o "en producción" -> "en producción".
/// - Ninguna en "por hacer"/"en producción" -> "en revisión".
/// - Si sale de "por hacer" y no tiene responsable, hereda el de alguna hija.
fn recalcular_padres(c: &Connection, mut padre_id: Option<String>) -> Resultado<()> {
    while let Some(pid) = padre_id {
        let mut padre = db_tareas::obtener(c, &pid)?;
        padre_id = padre.tarea_padre_id.clone();
        if padre.eliminada || padre.estado == EstadoTarea::Terminada {
            continue;
        }
        let hijas: Vec<Tarea> = db_tareas::hijas(c, &padre.id)?
            .into_iter()
            .filter(|h| !h.eliminada)
            .collect();
        if hijas.is_empty() {
            continue;
        }
        let padre_con_commits = !commits::de_tarea(c, &padre.id)?.is_empty();
        let derivado = if hijas.iter().all(|h| h.estado == EstadoTarea::PorHacer) {
            if padre_con_commits {
                EstadoTarea::EnProduccion
            } else {
                EstadoTarea::PorHacer
            }
        } else if hijas
            .iter()
            .any(|h| matches!(h.estado, EstadoTarea::PorHacer | EstadoTarea::EnProduccion))
        {
            EstadoTarea::EnProduccion
        } else {
            EstadoTarea::EnRevision
        };

        let heredado = if derivado != EstadoTarea::PorHacer && padre.asignado_a.is_none() {
            hijas.iter().find_map(|h| h.asignado_a.clone())
        } else {
            None
        };
        let cambio_estado = padre.estado != derivado;
        let cambio_responsable = heredado.is_some();
        if cambio_estado || cambio_responsable {
            padre.estado = derivado;
            if let Some(resp) = heredado {
                padre.asignado_a = Some(resp);
            }
            db_tareas::actualizar(c, &padre)?;
        }
    }
    Ok(())
}

fn fecha_corta_de_iso(ahora: &str) -> String {
    ahora.get(..10).unwrap_or(ahora).to_string()
}

fn fecha_de_iso_en_zona(ahora: &str, zona: &impl chrono::TimeZone) -> String {
    chrono::DateTime::parse_from_rfc3339(ahora)
        .map(|fecha| fecha.with_timezone(zona).date_naive().to_string())
        .unwrap_or_else(|_| fecha_corta_de_iso(ahora))
}

fn aplicar_cambiar_estado(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadCambiarEstado,
    ahora: &str,
) -> Resultado<Vec<String>> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if payload.estado == EstadoTarea::Terminada {
        if let Some(rol) = rol_conocido {
            if !rol.es_lider_o_admin() {
                return Err(Error::Validacion(
                    "Solo un Líder o Administrador puede marcar una tarea como terminada".into(),
                ));
            }
        }
    }

    let descendientes = descendientes_activos(c, &tarea.id)?;
    let mut ids_subarbol = vec![tarea.id.clone()];
    ids_subarbol.extend(descendientes.iter().map(|d| d.id.clone()));

    let mut aviso_prestamos = Vec::new();
    if matches!(
        payload.estado,
        EstadoTarea::EnRevision | EstadoTarea::Terminada
    ) {
        if tarea.tipo == TipoTarea::SinDefinir {
            return Err(Error::Validacion(
                "La subtarea En espera aún no tiene rama propia; crea su rama primero".into(),
            ));
        }
        if tarea.pendiente_aprobacion {
            return Err(Error::Validacion(format!(
                "La tarea {} sigue pendiente de aprobación",
                tarea.id
            )));
        }
        if descendientes
            .iter()
            .any(|h| h.tipo == TipoTarea::SinDefinir)
        {
            return Err(Error::Validacion(format!(
                "La tarea {} tiene cambios En espera: crea una rama para ellos antes de mandarla a revisión",
                tarea.id
            )));
        }
        let abiertas: Vec<&str> = descendientes
            .iter()
            .filter(|h| {
                if payload.estado == EstadoTarea::Terminada {
                    h.estado != EstadoTarea::Terminada
                } else {
                    matches!(h.estado, EstadoTarea::PorHacer | EstadoTarea::EnProduccion)
                }
            })
            .map(|h| h.id.as_str())
            .collect();
        if !abiertas.is_empty() {
            return Err(Error::Validacion(format!(
                "La tarea {} todavía tiene subtareas abiertas: {}",
                tarea.id,
                abiertas.join(", ")
            )));
        }
        if payload.estado == EstadoTarea::Terminada {
            let tocados = prestamos_con_tocados_origenes(c, &ids_subarbol)?;
            if !tocados.is_empty() {
                return Err(Error::Validacion(format!(
                    "Se tocaron cambios ajenos prestados de {}: elimínalos antes de terminar {}",
                    tocados.join(", "),
                    tarea.id
                )));
            }
        }
        let prestamos = prestamos_vigentes_origenes(c, &ids_subarbol)?;
        if payload.estado == EstadoTarea::Terminada && !prestamos.is_empty() {
            return Err(Error::Validacion(format!(
                "Antes de terminar {}, devuelve los cambios prestados de {}",
                tarea.id,
                prestamos.join(", ")
            )));
        }
        aviso_prestamos = prestamos;
    }

    if payload.estado == EstadoTarea::PorHacer {
        for tid in &ids_subarbol {
            if !commits::de_tarea(c, tid)?.is_empty() {
                return Err(Error::Validacion(format!(
                    "No se puede volver a 'por hacer': {tid} ya tiene envíos (hay progreso)"
                )));
            }
        }
    }

    let anterior_estado = tarea.estado;
    let autor = normalizar_email(autor_email);
    let propaga = !matches!(
        payload.estado,
        EstadoTarea::EnRevision | EstadoTarea::Terminada
    );

    if payload.estado != EstadoTarea::PorHacer && tarea.asignado_a.is_none() {
        tarea.asignado_a = descendientes
            .iter()
            .find_map(|d| d.asignado_a.clone())
            .or(Some(autor.clone()));
    }
    tarea.estado = payload.estado;
    if matches!(
        payload.estado,
        EstadoTarea::PorHacer | EstadoTarea::EnProduccion
    ) && anterior_estado != payload.estado
    {
        tarea.actividad_desde = Some(ahora.to_string());
    }
    if payload.estado == EstadoTarea::Terminada {
        // Los eventos anteriores a #107 conservan su interpretación original UTC.
        tarea.fecha_completada = Some(
            payload
                .fecha_completada
                .clone()
                .unwrap_or_else(|| fecha_corta_de_iso(ahora)),
        );
    }
    db_tareas::actualizar(c, &tarea)?;

    if propaga {
        for mut sub in descendientes {
            if payload.estado != EstadoTarea::PorHacer && sub.asignado_a.is_none() {
                sub.asignado_a = Some(autor.clone());
            }
            if matches!(
                payload.estado,
                EstadoTarea::PorHacer | EstadoTarea::EnProduccion
            ) && sub.estado != payload.estado
            {
                sub.actividad_desde = Some(ahora.to_string());
            }
            sub.estado = payload.estado;
            db_tareas::actualizar(c, &sub)?;
        }
    }

    recalcular_padres(c, tarea.tarea_padre_id.clone())?;

    if anterior_estado != EstadoTarea::EnRevision && payload.estado == EstadoTarea::EnRevision {
        let aviso = |correo: &str| Notificacion {
            id: format!("noti_rev_{}_{}_{}", tarea.id, correo, ahora),
            tipo: TipoNotificacion::TareaARevision,
            para: correo.to_string(),
            titulo: "Una tarea pasó a revisión".into(),
            cuerpo: format!("\"{}\" ({}) pasó a revisión.", tarea.titulo, tarea.id),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id.clone()),
            accionable: false,
        };
        emitir_a_roles_si_falta(c, &[Rol::Lider, Rol::Administrador], aviso)?;
        // El responsable de la general también puede aprobar sus subtareas (`exigir_revisor`).
        if let Some(padre) = &tarea.tarea_padre_id {
            let cargo = db_tareas::obtener(c, padre)?.asignado_a;
            if let Some(correo) = cargo.map(|x| normalizar_email(&x)).filter(|x| *x != autor) {
                emitir_si_falta(c, &aviso(&correo))?;
            }
        }
    }

    Ok(aviso_prestamos)
}

fn exigir_progreso_borrable(tarea: &Tarea) -> Resultado<()> {
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada; reábrela primero si necesitas revertirla",
            tarea.id
        )));
    }
    Ok(())
}

fn aplicar_borrar_progreso(c: &Connection, payload: &PayloadBorrarProgreso) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    exigir_progreso_borrable(&tarea)?;

    let descendientes = descendientes_activos(c, &tarea.id)?;
    commits::borrar_de_tarea(c, &tarea.id)?;
    commits::borrar_prestamos_de_tarea(c, &tarea.id)?;
    tarea.estado = EstadoTarea::PorHacer;
    db_tareas::actualizar(c, &tarea)?;

    for mut sub in descendientes {
        commits::borrar_de_tarea(c, &sub.id)?;
        commits::borrar_prestamos_de_tarea(c, &sub.id)?;
        sub.estado = EstadoTarea::PorHacer;
        db_tareas::actualizar(c, &sub)?;
    }

    recalcular_padres(c, tarea.tarea_padre_id)?;
    Ok(())
}

fn aplicar_reabrir_tarea(
    c: &Connection,
    rol_conocido: Option<Rol>,
    payload: &PayloadReabrirTarea,
    ahora: &str,
) -> Resultado<()> {
    let motivo = payload.motivo.trim();
    if motivo.is_empty() {
        return Err(Error::Validacion(
            "Escribe un motivo para reabrir la tarea".into(),
        ));
    }
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "Solo se pueden reabrir tareas terminadas ({} está en '{}')",
            tarea.id,
            tarea.estado.como_texto()
        )));
    }
    if tarea.reaperturas >= 3 {
        if let Some(rol) = rol_conocido {
            if rol != Rol::Administrador {
                return Err(Error::Validacion(
                    "Esta tarea ya se reabrió 3 veces; solo un Administrador puede volver a reabrirla"
                        .into(),
                ));
            }
        }
    }

    tarea.reaperturas += 1;
    tarea.estado = EstadoTarea::EnRevision;
    tarea.fecha_completada = None;
    db_tareas::actualizar(c, &tarea)?;
    recalcular_padres(c, tarea.tarea_padre_id.clone())?;

    emitir_a_roles_si_falta(c, &[Rol::Lider, Rol::Administrador], |correo| {
        Notificacion {
            id: format!("noti_reabrir_{}_{}_{}", tarea.id, tarea.reaperturas, correo),
            tipo: TipoNotificacion::TareaReabierta,
            para: correo.to_string(),
            titulo: "Tarea reabierta".into(),
            cuerpo: format!("{} ({}/3): {motivo}", tarea.id, tarea.reaperturas),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id.clone()),
            accionable: false,
        }
    })?;
    Ok(())
}

fn aplicar_aprobar_tareas(
    c: &Connection,
    rol_conocido: Option<Rol>,
    ids: &[String],
) -> Resultado<()> {
    exigir_lider_o_admin(rol_conocido)?;
    if ids.is_empty() {
        return Err(Error::Validacion(
            "Selecciona al menos una tarea para aprobar".into(),
        ));
    }
    for id in ids {
        let mut tarea = db_tareas::obtener(c, id)?;
        if tarea.eliminada {
            return Err(Error::Validacion(format!(
                "La tarea {} está en la Papelera y no se puede aprobar",
                tarea.id
            )));
        }
        if tarea.pendiente_aprobacion {
            tarea.pendiente_aprobacion = false;
            db_tareas::actualizar(c, &tarea)?;
        }
    }
    Ok(())
}

fn aplicar_editar_y_aprobar_tarea(
    c: &Connection,
    rol_conocido: Option<Rol>,
    payload: &PayloadEditarTarea,
    ahora: &str,
) -> Resultado<()> {
    exigir_lider_o_admin(rol_conocido)?;
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    aplicar_cambios_en_fila(&mut tarea, &payload.cambios)?;
    tarea.pendiente_aprobacion = false;
    db_tareas::actualizar(c, &tarea)?;

    emitir_si_falta(
        c,
        &Notificacion {
            id: format!("noti_edit_apr_{}_{}", tarea.id, ahora),
            tipo: TipoNotificacion::EditadaAprobada,
            para: normalizar_email(&tarea.creado_por),
            titulo: "Tu tarea pendiente fue editada y aprobada".into(),
            cuerpo: format!(
                "\"{}\" ({}) fue editada y aprobada.",
                tarea.titulo, tarea.id
            ),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id),
            accionable: false,
        },
    )
}

fn aplicar_advertir_tarea_pendiente(
    c: &Connection,
    rol_conocido: Option<Rol>,
    payload: &PayloadAdvertirTarea,
    ahora: &str,
) -> Resultado<()> {
    exigir_lider_o_admin(rol_conocido)?;
    let mensaje = payload.mensaje.trim();
    if mensaje.is_empty() {
        return Err(Error::Validacion(
            "Escribe un mensaje para advertir sobre la tarea".into(),
        ));
    }
    let tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if !tarea.pendiente_aprobacion {
        return Err(Error::Validacion(format!(
            "La tarea {} ya fue aprobada",
            tarea.id
        )));
    }
    emitir_si_falta(
        c,
        &Notificacion {
            id: format!("noti_adv_{}_{}", tarea.id, ahora),
            tipo: TipoNotificacion::Advertencia,
            para: normalizar_email(&tarea.creado_por),
            titulo: "Advertencia sobre tu tarea pendiente".into(),
            cuerpo: format!("Sobre \"{}\" ({}): {mensaje}", tarea.titulo, tarea.id),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id),
            accionable: false,
        },
    )
}

fn aplicar_proponer_edicion(
    c: &Connection,
    autor_email: &str,
    payload: &PayloadProponerEdicion,
    ahora: &str,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera y no se puede editar",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::PorHacer {
        return Err(Error::Validacion(
            "Solo se puede editar una tarea en 'Sin asignar' o 'Por hacer'".into(),
        ));
    }

    let titulo = payload.titulo.trim();
    if titulo.is_empty() {
        return Err(Error::Validacion("El título es obligatorio".into()));
    }
    let detalles = payload.detalles.trim();

    let mut nuevos = ediciones::Campos::new();
    let mut anteriores = ediciones::Campos::new();
    if titulo != tarea.titulo {
        nuevos.insert("titulo".into(), titulo.to_string());
        anteriores.insert("titulo".into(), tarea.titulo.clone());
    }
    if detalles != tarea.detalles {
        nuevos.insert("detalles".into(), detalles.to_string());
        anteriores.insert("detalles".into(), tarea.detalles.clone());
    }
    if nuevos.is_empty() {
        return Err(Error::Validacion(
            "No hay cambios en título ni detalles".into(),
        ));
    }

    let campos_cambiados: Vec<&str> = nuevos.keys().map(String::as_str).collect();
    let resumen_campos = campos_cambiados.join(", ");
    let creador = normalizar_email(autor_email);

    ediciones::guardar_o_sumar(
        c,
        &ediciones::EdicionPendiente {
            id: payload.edicion_id.clone(),
            tarea_id: tarea.id.clone(),
            campos_nuevos: nuevos,
            campos_anteriores: anteriores,
            motivo: limpiar_opcional(payload.motivo.clone()),
            creado_por: creador.clone(),
            fecha: payload.fecha.clone(),
        },
    )?;

    tarea.titulo = titulo.to_string();
    tarea.detalles = detalles.to_string();
    db_tareas::actualizar(c, &tarea)?;

    emitir_a_roles_si_falta(c, &[Rol::Lider, Rol::Administrador], |correo| {
        Notificacion {
            id: format!("noti_ep_{}_{}_{}", tarea.id, correo, ahora),
            tipo: TipoNotificacion::EdicionPendiente,
            para: correo.to_string(),
            titulo: "Hay una edición de tarea por aprobar".into(),
            cuerpo: format!(
                "\"{}\" ({}) fue editada por {} ({}).",
                tarea.titulo, tarea.id, creador, resumen_campos
            ),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id.clone()),
            accionable: true,
        }
    })?;
    Ok(())
}

fn aplicar_aprobar_modificaciones(
    c: &Connection,
    rol_conocido: Option<Rol>,
    ids: &[String],
) -> Resultado<()> {
    exigir_lider_o_admin(rol_conocido)?;
    if ids.is_empty() {
        return Err(Error::Validacion(
            "Selecciona al menos una edición para aprobar".into(),
        ));
    }
    for id in ids {
        let tarea = db_tareas::obtener(c, id)?;
        if tarea.eliminada {
            return Err(Error::Validacion(format!(
                "La tarea {} está en la Papelera",
                tarea.id
            )));
        }
        if ediciones::quitar(c, &tarea.id)?.is_none() {
            return Err(Error::Validacion(format!(
                "La tarea {} no tiene ediciones pendientes",
                tarea.id
            )));
        }
    }
    Ok(())
}

fn aplicar_rechazar_modificacion(
    c: &Connection,
    rol_conocido: Option<Rol>,
    id: &str,
) -> Resultado<()> {
    exigir_lider_o_admin(rol_conocido)?;
    let mut tarea = db_tareas::obtener(c, id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    let edicion = ediciones::quitar(c, &tarea.id)?.ok_or_else(|| {
        Error::Validacion(format!(
            "La tarea {} no tiene ediciones pendientes",
            tarea.id
        ))
    })?;
    if let Some(prev_titulo) = edicion.campos_anteriores.get("titulo") {
        tarea.titulo = prev_titulo.clone();
    }
    if let Some(prev_detalles) = edicion.campos_anteriores.get("detalles") {
        tarea.detalles = prev_detalles.clone();
    }
    db_tareas::actualizar(c, &tarea)
}

fn recolectar_descendientes_activas(
    c: &Connection,
    padre_id: &str,
    salida: &mut Vec<Tarea>,
) -> Resultado<()> {
    for hija in db_tareas::hijas(c, padre_id)? {
        if !hija.eliminada && hija.estado != EstadoTarea::Terminada {
            let hija_id = hija.id.clone();
            salida.push(hija);
            recolectar_descendientes_activas(c, &hija_id, salida)?;
        }
    }
    Ok(())
}

fn recolectar_descendientes_papelera(
    c: &Connection,
    padre_id: &str,
    salida: &mut Vec<Tarea>,
) -> Resultado<()> {
    for hija in db_tareas::hijas(c, padre_id)? {
        if hija.eliminada {
            let hija_id = hija.id.clone();
            salida.push(hija);
            recolectar_descendientes_papelera(c, &hija_id, salida)?;
        }
    }
    Ok(())
}

fn aplicar_eliminar_tarea(
    c: &Connection,
    rol_conocido: Option<Rol>,
    autor_email: &str,
    payload: &PayloadEliminarTarea,
    ahora: &str,
) -> Resultado<Vec<Tarea>> {
    let rol = rol_conocido.ok_or(Error::SinPermiso)?;
    let justificacion = payload.justificacion.trim();
    let justificacion = if justificacion.is_empty() {
        "Enviada a la Papelera"
    } else {
        justificacion
    };
    let raiz = db_tareas::obtener(c, &payload.id)?;
    if raiz.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está en la Papelera",
            raiz.id
        )));
    }
    let raiz_id = raiz.id.clone();
    let padre_raiz = raiz.tarea_padre_id.clone();

    let mut cola = vec![raiz];
    recolectar_descendientes_activas(c, &raiz_id, &mut cola)?;
    // Eliminar un padre no permite borrar subtareas creadas por otra persona.
    if !rol.es_lider_o_admin()
        && cola
            .iter()
            .any(|t| normalizar_email(&t.creado_por) != normalizar_email(autor_email))
    {
        return Err(Error::SinPermiso);
    }

    let mut actualizadas = Vec::with_capacity(cola.len());
    for (idx, mut tarea) in cola.into_iter().enumerate() {
        let es_raiz = idx == 0;
        let motivo_fila = if es_raiz {
            justificacion.to_string()
        } else {
            format!("eliminada junto con su tarea padre {raiz_id}: {justificacion}")
        };
        let cuerpo = if es_raiz {
            format!(
                "\"{}\" ({}) fue enviada a la Papelera. Motivo: {}",
                tarea.titulo, tarea.id, justificacion
            )
        } else {
            format!(
                "\"{}\" ({}) fue enviada a la Papelera junto con su tarea padre {raiz_id}. Motivo: {justificacion}",
                tarea.titulo, tarea.id
            )
        };

        tarea.eliminada = true;
        tarea.justificacion_eliminacion = Some(motivo_fila);
        tarea.fecha_eliminacion = Some(ahora.to_string());
        tarea.pendiente_aprobacion = false;
        ediciones::quitar(c, &tarea.id)?;
        db_tareas::actualizar(c, &tarea)?;

        emitir_si_falta(
            c,
            &Notificacion {
                id: format!("noti_elim_{}_{}", tarea.id, ahora),
                tipo: TipoNotificacion::TareaEliminada,
                para: normalizar_email(&tarea.creado_por),
                titulo: "Tu tarea fue eliminada".into(),
                cuerpo,
                leida: false,
                fecha: ahora.to_string(),
                tarea_id: Some(tarea.id.clone()),
                accionable: false,
            },
        )?;
        actualizadas.push(tarea);
    }

    if let Some(pid) = padre_raiz.as_deref() {
        if let Some(padre) = db_tareas::buscar(c, pid)? {
            if !padre.eliminada {
                recalcular_padres(c, Some(pid.to_string()))?;
            }
        }
    }

    Ok(actualizadas)
}

fn aplicar_restaurar_tarea(
    c: &Connection,
    rol_conocido: Option<Rol>,
    id: &str,
) -> Resultado<Vec<Tarea>> {
    exigir_lider_o_admin(rol_conocido)?;
    let raiz = db_tareas::obtener(c, id)?;
    if !raiz.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} no está en la Papelera",
            raiz.id
        )));
    }
    if let Some(padre) = raiz.tarea_padre_id.as_deref() {
        if db_tareas::obtener(c, padre)?.eliminada {
            return Err(Error::Validacion(format!(
                "Su tarea padre {padre} está en la Papelera: restáurala primero"
            )));
        }
    }
    // Las que ya estaban en la Papelera por su cuenta tienen otra fecha y se quedan ahí.
    let cuando = raiz.fecha_eliminacion.clone();
    let (raiz_id, padre) = (raiz.id.clone(), raiz.tarea_padre_id.clone());
    let mut lista = vec![raiz];
    recolectar_descendientes_papelera(c, &raiz_id, &mut lista)?;
    lista.retain(|t| t.fecha_eliminacion == cuando);
    for t in &mut lista {
        t.eliminada = false;
        t.justificacion_eliminacion = None;
        t.fecha_eliminacion = None;
        // Un sprint que se cerró mientras tanto ya no recibe tareas.
        if let Some(s) = t.sprint_id.as_deref() {
            if crate::db::sprints::buscar(c, s)?.map_or(true, |s| s.cerrado) {
                t.sprint_id = None;
            }
        }
        db_tareas::actualizar(c, t)?;
    }
    recalcular_padres(c, padre)?;
    Ok(lista)
}

/// `solo_de`: si viene, todo lo que se borra tiene que haberlo creado esa persona.
fn aplicar_eliminar_definitivamente(
    c: &Connection,
    solo_de: Option<&str>,
    id: &str,
) -> Resultado<Vec<Tarea>> {
    let raiz = db_tareas::obtener(c, id)?;
    if !raiz.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} debe estar en la Papelera para eliminarla definitivamente",
            raiz.id
        )));
    }
    let raiz_id = raiz.id.clone();
    let mut purgadas = vec![raiz];
    recolectar_descendientes_papelera(c, &raiz_id, &mut purgadas)?;
    if let Some(yo) = solo_de.map(normalizar_email) {
        if purgadas
            .iter()
            .any(|t| normalizar_email(&t.creado_por) != yo)
        {
            return Err(Error::SinPermiso);
        }
    }

    // Borrar de hojas a raíz por orden limpio.
    for t in purgadas.iter().rev() {
        db_tareas::borrar_fila(c, &t.id)?;
    }
    Ok(purgadas)
}

fn aplicar_cerrar_por_deteccion(c: &Connection, id: &str, fecha_completada: &str) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Ok(());
    }
    let padre = tarea.tarea_padre_id.clone();
    tarea.estado = EstadoTarea::Terminada;
    tarea.fecha_completada = Some(fecha_completada.to_string());
    tarea.modificada = false;
    db_tareas::actualizar(c, &tarea)?;
    recalcular_padres(c, padre)
}

fn aplicar_hacer_checkin(c: &Connection, payload: &PayloadHacerCheckin) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.commit.tarea_id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if let Some(tipo) = payload.commit.tipo {
        validar_tipo_creacion(tipo)?;
    }
    commits::guardar(c, &payload.commit)?;
    let visto = tarea
        .ultimo_changeset_visto
        .unwrap_or(0)
        .max(payload.changeset);
    let mut cambio = false;
    let iniciada = tarea.estado == EstadoTarea::PorHacer;
    if iniciada {
        tarea.estado = EstadoTarea::EnProduccion;
        cambio = true;
    }
    if tarea.ultimo_changeset_visto != Some(visto) {
        tarea.ultimo_changeset_visto = Some(visto);
        cambio = true;
    }
    if !payload.commit.fecha.trim().is_empty() {
        tarea.actividad_desde = Some(payload.commit.fecha.clone());
        cambio = true;
    }
    if cambio {
        db_tareas::actualizar(c, &tarea)?;
    }
    if iniciada {
        recalcular_padres(c, tarea.tarea_padre_id)?;
    }
    Ok(())
}

fn aplicar_crear_en_espera(c: &Connection, tarea: &Tarea) -> Resultado<()> {
    if tarea.tipo != TipoTarea::SinDefinir {
        return Err(Error::Validacion(
            "La subtarea En espera debe ser de tipo 'Sin definir'".into(),
        ));
    }
    let padre_id = tarea
        .tarea_padre_id
        .as_deref()
        .ok_or_else(|| Error::Validacion("La subtarea En espera requiere tarea_padre_id".into()))?;
    let padre = db_tareas::obtener(c, padre_id)?;
    if padre.eliminada || padre.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea padre {} ya está cerrada o en la Papelera",
            padre.id
        )));
    }
    if db_tareas::hijas(c, padre_id)?
        .into_iter()
        .any(|h| !h.eliminada && h.tipo == TipoTarea::SinDefinir)
    {
        return Ok(());
    }
    db_tareas::insertar(c, tarea)?;
    recalcular_padres(c, Some(padre.id))
}

fn aplicar_quitar_en_espera(c: &Connection, id: &str) -> Resultado<()> {
    let Some(tarea) = db_tareas::buscar(c, id)? else {
        return Ok(());
    };
    if tarea.tipo != TipoTarea::SinDefinir {
        return Err(Error::Validacion(format!(
            "La tarea {} ya fue convertida en subtarea y no se puede quitar como En espera",
            tarea.id
        )));
    }
    let padre_id = tarea.tarea_padre_id.clone();
    db_tareas::borrar_fila(c, &tarea.id)?;
    recalcular_padres(c, padre_id)
}

fn aplicar_crear_rama_desde_espera(
    c: &Connection,
    payload: &PayloadCrearRamaDesdeEspera,
    ahora: &str,
) -> Resultado<()> {
    validar_tipo_creacion(payload.tipo)?;
    let titulo = payload.titulo.trim();
    if titulo.is_empty() {
        return Err(Error::Validacion(
            "El título de la subtarea es obligatorio".into(),
        ));
    }
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.tipo != TipoTarea::SinDefinir {
        return Err(Error::Validacion(format!(
            "La tarea {} no está En espera",
            tarea.id
        )));
    }
    let rama = validar_ruta_rama_tarea(&payload.rama)?;
    let padre = tarea.tarea_padre_id.clone();

    tarea.titulo = titulo.to_string();
    tarea.detalles = payload.detalles.trim().to_string();
    tarea.tipo = payload.tipo;
    tarea.estado = EstadoTarea::EnProduccion;
    tarea.pendiente_aprobacion = false;
    tarea.asignado_a = Some(normalizar_email(&payload.asignado_a));
    tarea.modo_trabajo = Some(MODO_RAMA.to_string());
    tarea.rama_asociada = Some(rama);
    tarea.actividad_desde = Some(ahora.to_string());
    tarea.ultimo_changeset_visto = Some(payload.ultimo_changeset_visto);
    db_tareas::actualizar(c, &tarea)?;
    recalcular_padres(c, padre)
}

fn aplicar_traer_cambios(c: &Connection, payload: &PayloadTraerCambios) -> Resultado<()> {
    let mut destino = db_tareas::obtener(c, &payload.prestamo.tarea_id)?;
    if destino.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            destino.id
        )));
    }
    if destino.estado == EstadoTarea::Terminada {
        return Err(Error::Validacion(format!(
            "La tarea {} ya está terminada",
            destino.id
        )));
    }
    let _origen = db_tareas::obtener(c, &payload.prestamo.origen_id)?;
    commits::insertar_prestamo(c, &payload.prestamo)?;
    if let Some(cs) = payload.ultimo_changeset_visto {
        let visto = destino.ultimo_changeset_visto.unwrap_or(0).max(cs);
        if destino.ultimo_changeset_visto != Some(visto) {
            destino.ultimo_changeset_visto = Some(visto);
            db_tareas::actualizar(c, &destino)?;
        }
    }
    Ok(())
}

fn aplicar_devolver_cambios(c: &Connection, payload: &PayloadDevolverCambios) -> Resultado<()> {
    commits::quitar_prestamo(
        c,
        &payload.prestamo_id,
        &payload.quitado_por,
        &payload.quitado_en,
    )
}

fn aplicar_eliminar_cambios_ajenos(
    c: &Connection,
    payload: &PayloadEliminarCambiosAjenos,
) -> Resultado<()> {
    let prestamo = commits::obtener_prestamo(c, &payload.prestamo_id)?;
    commits::limpiar_tocados(c, &prestamo.id, payload.changeset_limpio)?;
    if let Some(cs) = payload.changeset_limpio {
        let mut tarea = db_tareas::obtener(c, &prestamo.tarea_id)?;
        let visto = tarea.ultimo_changeset_visto.unwrap_or(0).max(cs);
        if tarea.ultimo_changeset_visto != Some(visto) {
            tarea.ultimo_changeset_visto = Some(visto);
            db_tareas::actualizar(c, &tarea)?;
        }
    }
    Ok(())
}

fn aplicar_asignar_revision(
    c: &Connection,
    rol_conocido: Option<Rol>,
    payload: &PayloadAsignarRevision,
    ahora: &str,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::EnRevision {
        return Err(Error::Validacion(format!(
            "Solo se elige revisor de una tarea en revisión ({} está en '{}')",
            tarea.id,
            tarea.estado.como_texto()
        )));
    }
    let revisor = normalizar_email(&payload.revisor);
    let es_revisor_valido = usuarios::listar(c)?
        .into_iter()
        .any(|u| u.email == revisor && u.rol.es_lider_o_admin());
    if !es_revisor_valido {
        return Err(Error::Validacion(format!(
            "{revisor} no es Líder ni Administrador del proyecto"
        )));
    }
    if let Some(rol) = rol_conocido {
        if !rol.es_lider_o_admin() {
            return Err(Error::SinPermiso);
        }
        if tarea.lider_revision_asignado.is_some() && rol != Rol::Administrador {
            return Err(Error::Validacion(format!(
                "La tarea {} ya tiene revisor; solo el Administrador puede cambiarlo",
                tarea.id
            )));
        }
    }
    if tarea.lider_revision_asignado.as_deref() == Some(revisor.as_str()) {
        return Ok(());
    }
    tarea.lider_revision_asignado = Some(revisor.clone());
    db_tareas::actualizar(c, &tarea)?;
    emitir_si_falta(
        c,
        &Notificacion {
            id: format!("noti_revasig_{}_{}_{}", tarea.id, revisor, ahora),
            tipo: TipoNotificacion::RevisionAsignada,
            para: revisor,
            titulo: "Se te asignó revisar una tarea".into(),
            cuerpo: format!("Se te asignó revisar \"{}\" ({}).", tarea.titulo, tarea.id),
            leida: false,
            fecha: ahora.to_string(),
            tarea_id: Some(tarea.id.clone()),
            accionable: false,
        },
    )
}

fn aplicar_autorizar_merge(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadAutorizarMerge,
    ahora: &str,
) -> Resultado<()> {
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado == EstadoTarea::Terminada {
        return Ok(());
    }
    exigir_revisor(c, autor_email, rol_conocido, &tarea)?;
    let padre = tarea.tarea_padre_id.clone();
    tarea.estado = EstadoTarea::Terminada;
    tarea.fecha_completada = Some(payload.fecha_completada.clone());
    tarea.modificada = false;
    db_tareas::actualizar(c, &tarea)?;
    let quien = normalizar_email(autor_email);
    if let Some(responsable) = tarea
        .asignado_a
        .as_deref()
        .map(normalizar_email)
        .filter(|r| *r != quien)
    {
        emitir_si_falta(
            c,
            &Notificacion {
                id: format!(
                    "noti_unida_{}_{}_{}",
                    tarea.id,
                    tarea.reaperturas,
                    payload.changeset.unwrap_or(0)
                ),
                tipo: TipoNotificacion::EditadaAprobada,
                para: responsable,
                titulo: "Aprobaron tu tarea".into(),
                cuerpo: format!("\"{}\" ({}) ya está unida.", tarea.titulo, tarea.id),
                leida: false,
                fecha: ahora.to_string(),
                tarea_id: Some(tarea.id.clone()),
                accionable: false,
            },
        )?;
    }
    recalcular_padres(c, padre)
}

fn aplicar_rechazar_revision(
    c: &Connection,
    autor_email: &str,
    rol_conocido: Option<Rol>,
    payload: &PayloadRechazarRevision,
    ahora: &str,
) -> Resultado<()> {
    let motivo = payload.motivo.trim();
    if motivo.is_empty() {
        return Err(Error::Validacion("Escribe el motivo del rechazo".into()));
    }
    let mut tarea = db_tareas::obtener(c, &payload.id)?;
    if tarea.eliminada {
        return Err(Error::Validacion(format!(
            "La tarea {} está en la Papelera",
            tarea.id
        )));
    }
    if tarea.estado != EstadoTarea::EnRevision {
        return Err(Error::Validacion(format!(
            "Solo se rechaza una tarea en revisión ({} está en '{}')",
            tarea.id,
            tarea.estado.como_texto()
        )));
    }
    exigir_revisor(c, autor_email, rol_conocido, &tarea)?;

    let padre = tarea.tarea_padre_id.clone();
    tarea.estado = EstadoTarea::EnProduccion;
    tarea.motivo_rechazo = Some(motivo.to_string());
    db_tareas::actualizar(c, &tarea)?;
    for mut sub in descendientes_activos(c, &tarea.id)? {
        if sub.estado != EstadoTarea::EnProduccion {
            sub.estado = EstadoTarea::EnProduccion;
            db_tareas::actualizar(c, &sub)?;
        }
    }
    recalcular_padres(c, padre)?;

    if let Some(responsable) = tarea.asignado_a.clone() {
        emitir_si_falta(
            c,
            &Notificacion {
                id: format!("noti_rechazo_{}_{}", tarea.id, ahora),
                tipo: TipoNotificacion::TareaRechazada,
                para: responsable,
                titulo: "Tu tarea fue rechazada en revisión".into(),
                cuerpo: format!(
                    "\"{}\" ({}) volvió a producción. Motivo: {motivo}",
                    tarea.titulo, tarea.id
                ),
                leida: false,
                fecha: ahora.to_string(),
                tarea_id: Some(tarea.id.clone()),
                accionable: false,
            },
        )?;
    }
    Ok(())
}

/// Comprueba si un evento `tomar_tarea` entrante (`evento_id`, `evento`, con su `orden` en el servidor)
/// choca contra una toma previa de otra persona sobre la misma tarea (#97). Gana la que llegó antes al
/// servidor (#239). Hasta #244, con `ops/`, se comparaba `(timestamp, usuario, archivo)`.
pub fn detectar_doble_toma(
    c: &Connection,
    orden: i64,
    evento_id: &str,
    evento: &Evento,
) -> Resultado<Option<InfoDobleToma>> {
    if evento.tipo != "tomar_tarea" {
        return Ok(None);
    }
    let Ok(entrante) = serde_json::from_value::<PayloadTomarTarea>(evento.payload.clone()) else {
        return Ok(None);
    };
    let Ok(tarea) = db_tareas::obtener(c, &entrante.id) else {
        return Ok(None);
    };
    if tarea.eliminada || tarea.estado != EstadoTarea::PorHacer {
        return Ok(None);
    }
    let Some(ref actual_email) = tarea.asignado_a else {
        return Ok(None);
    };
    let entrante_email = normalizar_email(&evento.usuario);
    if normalizar_email(&entrante.asignado_a) != entrante_email
        || normalizar_email(actual_email) == entrante_email
    {
        return Ok(None);
    }
    let rama_actual = tarea.rama_asociada.clone().unwrap_or_default();
    let rama_entrante = match validar_ruta_rama_tarea(&entrante.rama_asociada) {
        Ok(r) => r,
        Err(_) => return Ok(None),
    };

    let (actual_en_ops, entrante_gana) =
        buscar_toma_rival_servidor(c, &tarea.id, actual_email, orden)?;

    if entrante_gana {
        let (id_actual, ev_actual) = actual_en_ops.unwrap();
        let payload_actual = serde_json::from_value::<PayloadTomarTarea>(ev_actual.payload).ok();
        let cs_inicial_perdedor = payload_actual
            .as_ref()
            .and_then(|p| p.ultimo_changeset_visto)
            .or(tarea.ultimo_changeset_visto);
        Ok(Some(InfoDobleToma {
            tarea_id: tarea.id,
            titulo: tarea.titulo,
            ganador: entrante_email,
            rama_ganador: rama_entrante,
            perdedor: normalizar_email(actual_email),
            rama_perdedor: rama_actual,
            cs_inicial_perdedor,
            evento_perdedor_id: id_actual,
            revertir_a_entrante: Some(entrante),
        }))
    } else {
        Ok(Some(InfoDobleToma {
            tarea_id: tarea.id,
            titulo: tarea.titulo,
            ganador: normalizar_email(actual_email),
            rama_ganador: rama_actual,
            perdedor: entrante_email,
            rama_perdedor: rama_entrante,
            cs_inicial_perdedor: entrante.ultimo_changeset_visto,
            evento_perdedor_id: evento_id.to_string(),
            revertir_a_entrante: None,
        }))
    }
}

/// La toma rival (la de `usuario` sobre `tarea_id`) cuando el entrante viene del servidor con `orden`,
/// y si el entrante le gana:
/// - Si la rival ya bajó del servidor (`eventos_servidor`), gana la de `orden` menor.
/// - Si sigue en la bandeja de salida de esta máquina, todavía no llegó al servidor: llegará después
///   del entrante, así que el entrante gana (igual que lo verán las demás máquinas).
/// - Si no está en ninguna (p. ej. la asignó un Líder con `asignar_tarea`), el entrante pierde.
///
/// La bandeja y la bajada no se cruzan: la app sube la bandeja y después baja, en la misma vuelta.
fn buscar_toma_rival_servidor(
    c: &Connection,
    tarea_id: &str,
    usuario: &str,
    orden_entrante: i64,
) -> Resultado<(Option<(String, Evento)>, bool)> {
    let usuario = normalizar_email(usuario);
    let bajada: Option<(String, i64, String, String)> = c
        .query_row(
            "SELECT id, orden, payload, recibido_en FROM eventos_servidor
             WHERE tipo = 'tomar_tarea' AND tarea_id = ?1 AND usuario = ?2
             ORDER BY orden LIMIT 1",
            params![tarea_id, usuario],
            |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?, f.get(3)?)),
        )
        .optional()?;
    let armar = |id: String, payload: String, timestamp: String| {
        let mut ev = Evento::nuevo(
            "tomar_tarea",
            Some(tarea_id),
            &usuario,
            serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        );
        ev.timestamp = timestamp;
        (id, ev)
    };
    if let Some((id, orden, payload, recibido_en)) = bajada {
        return Ok((
            Some(armar(id, payload, recibido_en)),
            orden_entrante < orden,
        ));
    }
    // La bandeja solo tiene eventos de esta máquina: la toma es de `usuario` si su payload lo dice.
    let mut consulta = c.prepare(
        "SELECT id, payload, creado_en FROM bandeja_salida
         WHERE tipo = 'tomar_tarea' AND tarea_id = ?1 ORDER BY rowid",
    )?;
    let filas = consulta.query_map([tarea_id], |f| {
        Ok((
            f.get::<_, String>(0)?,
            f.get::<_, String>(1)?,
            f.get::<_, String>(2)?,
        ))
    })?;
    for fila in filas {
        let (id, payload, creado_en) = fila?;
        let es_de_usuario = serde_json::from_str::<PayloadTomarTarea>(&payload)
            .is_ok_and(|p| normalizar_email(&p.asignado_a) == usuario);
        if es_de_usuario {
            return Ok((Some(armar(id, payload, creado_en)), true));
        }
    }
    Ok((None, false))
}

/// Resuelve una colisión de doble toma (#97) una vez comprobado si la rama del
/// perdedor ya tiene changesets reales:
/// - Sin changesets: revierte la toma al ganador (si hace falta) y notifica al
///   perdedor con la acción `"Volver mi workspace a dev"`.
/// - Con changesets: no revierte ni borra; avisa a ambos y a cada Líder/Admin.
///
/// Devuelve `true` si el evento entrante se aplicó como ganador (reemplazando la
/// toma local previa), o `false` si se conservó al ganador actual.
pub fn aplicar_resolucion_doble_toma(
    c: &Connection,
    info: &InfoDobleToma,
    tiene_changesets: bool,
    ahora: &str,
) -> Resultado<bool> {
    if tiene_changesets {
        let mut destinatarios = vec![info.ganador.clone(), info.perdedor.clone()];
        let usuarios = usuarios::listar(c)?
            .into_iter()
            .filter(|u| u.rol.es_lider_o_admin())
            .map(|u| u.email)
            .collect::<Vec<_>>();
        for correo in usuarios {
            if !destinatarios.contains(&correo) {
                destinatarios.push(correo);
            }
        }
        let titulo = format!("Doble toma con cambios en {}", info.tarea_id);
        let cuerpo = format!(
            "{} y {} tomaron {} ({}) casi a la vez y ya hay envíos en {}. Decidan manualmente cómo resolverlo.",
            info.ganador, info.perdedor, info.tarea_id, info.titulo, info.rama_perdedor
        );
        for para in destinatarios {
            let n = Notificacion {
                id: format!("N-doble-cs-{}-{para}", info.evento_perdedor_id),
                tipo: TipoNotificacion::Advertencia,
                para: para.clone(),
                titulo: titulo.clone(),
                cuerpo: cuerpo.clone(),
                leida: false,
                fecha: ahora.to_string(),
                tarea_id: Some(info.tarea_id.clone()),
                accionable: false,
            };
            emitir_si_falta(c, &n)?;
        }
        return Ok(false);
    }

    let mut aplicado_entrante = false;
    if let Some(ref ganador_payload) = info.revertir_a_entrante {
        let mut tarea = db_tareas::obtener(c, &info.tarea_id)?;
        tarea.asignado_a = Some(normalizar_email(&ganador_payload.asignado_a));
        tarea.modo_trabajo = Some(MODO_RAMA.to_string());
        tarea.rama_asociada = Some(validar_ruta_rama_tarea(&ganador_payload.rama_asociada)?);
        tarea.ultimo_changeset_visto = ganador_payload.ultimo_changeset_visto;
        db_tareas::actualizar(c, &tarea)?;

        for anc in &ganador_payload.ramas_ancestros {
            if let Ok(mut fila_anc) = db_tareas::obtener(c, &anc.id) {
                if !fila_anc.eliminada && fila_anc.rama_asociada.is_none() {
                    fila_anc.rama_asociada = Some(validar_ruta_rama_tarea(&anc.rama_asociada)?);
                    fila_anc.modo_trabajo = Some(MODO_RAMA.to_string());
                    if fila_anc.ultimo_changeset_visto.is_none() {
                        fila_anc.ultimo_changeset_visto = anc.ultimo_changeset_visto;
                    }
                    db_tareas::actualizar(c, &fila_anc)?;
                }
            }
        }
        aplicado_entrante = true;
    }

    let n = Notificacion {
        id: format!("N-doble-{}-{}", info.evento_perdedor_id, info.perdedor),
        tipo: TipoNotificacion::Advertencia,
        para: info.perdedor.clone(),
        titulo: format!("Tu toma de {} fue revertida", info.tarea_id),
        cuerpo: format!(
            "{} se adelantó al tomar {} ({}). Tu rama fue cerrada; usa \"Volver mi carpeta a dev\".",
            info.ganador, info.tarea_id, info.titulo
        ),
        leida: false,
        fecha: ahora.to_string(),
        tarea_id: Some(info.tarea_id.clone()),
        accionable: true,
    };
    emitir_si_falta(c, &n)?;
    Ok(aplicado_entrante)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::notificaciones;
    use crate::db::Db;
    use crate::eventos::lectura::{self};

    use chrono::{DateTime, Utc};
    use std::path::PathBuf;

    const ADMIN: &str = "admin@virustf.dev";
    const LIDER: &str = "lider@virustf.dev";
    const DEV: &str = "dev@virustf.dev";
    const TESTER: &str = "tester@virustf.dev";
    const COLAB: &str = "colab@virustf.dev";
    const AHORA: &str = "2026-11-15T15:00:00.000Z";
    const HOY: &str = "2026-11-15";

    struct Escenario {
        db_a: Db,
        db_b: Db,
    }

    impl Escenario {
        fn nuevo() -> Self {
            let db_a = Db::en_memoria().unwrap();
            let db_b = Db::en_memoria().unwrap();
            for db in [&db_a, &db_b] {
                let c = db.conexion();
                usuarios::insertar(
                    c,
                    &usuarios::Usuario {
                        email: ADMIN.into(),
                        nombre: "Admin".into(),
                        apellido: "Uno".into(),
                        rol: Rol::Administrador,
                        fecha_alta: HOY.into(),
                    },
                )
                .unwrap();
            }
            let esc = Self { db_a, db_b };
            for (correo, rol) in [
                (LIDER, Rol::Lider),
                (DEV, Rol::Desarrollador),
                (TESTER, Rol::Tester),
                (COLAB, Rol::ColaboradorExterno),
            ] {
                {
                    let u = crate::identidad::equipo::alta_de_prueba(
                        esc.db_a.conexion(),
                        correo,
                        rol,
                        HOY,
                    );
                    crate::db::usuarios::insertar(esc.db_b.conexion(), &u).unwrap();
                    u
                };
            }
            esc.sincronizar_b();
            esc
        }

        fn sincronizar_b(&self) -> lectura::ResumenSincronizacion {
            // Después de todos los eventos de las pruebas (llegan hasta las 16:xx). Con `AHORA` (15:00)
            // quedaban "en el futuro" y se ordenaban por la hora de su archivo, que puede empatar: B
            // aplicaba a veces un evento antes del que lo hace posible y lo descartaba.
            let ahora = DateTime::parse_from_rfc3339("2026-11-15T23:00:00.000Z")
                .unwrap()
                .with_timezone(&Utc);
            crate::eventos::servidor_de_prueba::entregar(self.db_b.conexion(), ahora).unwrap()
        }
    }

    fn datos_base(titulo: &str) -> DatosNuevaTarea {
        DatosNuevaTarea {
            titulo: titulo.into(),
            detalles: "Detalles iniciales".into(),
            tipo: TipoTarea::Scripting,
            tarea_padre_id: None,
            sprint_id: Some("S-1".into()),
            backlog_id: Some("B-1".into()),
            con_fecha: true,
            fecha_limite: Some("2026-12-01".into()),
        }
    }

    #[test]
    fn crear_tarea_deja_pendiente_segun_el_rol_y_viaja_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();

        // Líder y Administrador: aprobada de entrada (`pendiente_aprobacion = false`).
        let t_admin = crear(
            c,
            &AutorTarea {
                email: ADMIN,
                rol: Rol::Administrador,
            },
            &datos_base("Tarea de Admin"),
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();
        assert_eq!(t_admin.id, "T-101");
        assert!(!t_admin.pendiente_aprobacion);

        let t_lider = crear(
            c,
            &AutorTarea {
                email: LIDER,
                rol: Rol::Lider,
            },
            &datos_base("Tarea de Líder"),
            "2026-11-15T15:00:02.000Z",
            HOY,
        )
        .unwrap();
        assert_eq!(t_lider.id, "T-102");
        assert!(!t_lider.pendiente_aprobacion);

        // Desarrollador, Tester y Colaborador externo: nace con `pendiente_aprobacion = true`.
        for (esperado_id, correo, rol, ts) in [
            ("T-103", DEV, Rol::Desarrollador, "2026-11-15T15:00:03.000Z"),
            ("T-104", TESTER, Rol::Tester, "2026-11-15T15:00:04.000Z"),
            (
                "T-105",
                COLAB,
                Rol::ColaboradorExterno,
                "2026-11-15T15:00:05.000Z",
            ),
        ] {
            let t = crear(
                c,
                &AutorTarea { email: correo, rol },
                &datos_base(&format!("Tarea de {correo}")),
                ts,
                HOY,
            )
            .unwrap();
            assert_eq!(t.id, esperado_id);
            assert!(t.pendiente_aprobacion, "{rol:?} debe quedar pendiente");
            assert_eq!(t.creado_por, correo);
        }

        // B sincroniza y llega exactamente a la misma lista.
        let r = e.sincronizar_b();
        assert_eq!(r.aplicados, 5);
        assert_eq!(
            listar(e.db_b.conexion()).unwrap(),
            listar(e.db_a.conexion()).unwrap()
        );
    }

    #[test]
    fn crear_tarea_con_subtareas_encadena_ids_y_valida_niveles() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        let creadas = crear_con_subtareas(
            c,
            &dev,
            &DatosNuevaTareaConSubtareas {
                titulo: "Sistema de inventario".into(),
                detalles: "Con arrastrar y soltar".into(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: Some("S-1".into()),
                backlog_id: Some("B-1".into()),
                con_fecha: false,
                fecha_limite: Some("2026-12-01".into()),
                subtareas: vec![
                    DatosSubtareaNueva {
                        tipo: TipoTarea::UiInterfaz,
                        titulo: "Diseño de casillas".into(),
                        detalles: "Grid 4x5".into(),
                    },
                    DatosSubtareaNueva {
                        tipo: TipoTarea::Audio,
                        titulo: "Sonido al equipar".into(),
                        detalles: String::new(),
                    },
                ],
            },
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();

        assert_eq!(creadas.len(), 3);
        assert_eq!(creadas[0].id, "T-101");
        assert_eq!(
            creadas[0].fecha_limite, None,
            "con_fecha=false limpia fecha_limite"
        );
        assert!(creadas[0].pendiente_aprobacion);
        assert_eq!(creadas[1].id, "T-101-1");
        assert_eq!(creadas[1].tarea_padre_id.as_deref(), Some("T-101"));
        assert_eq!(creadas[1].sprint_id.as_deref(), Some("S-1"));
        assert_eq!(creadas[1].backlog_id.as_deref(), Some("B-1"));
        assert!(creadas[1].pendiente_aprobacion);
        assert_eq!(creadas[2].id, "T-101-2");

        // Subtarea de subtarea (`T-101-1-1`, 5° nivel en Unity VC): permitida.
        let nieto = crear(
            c,
            &dev,
            &DatosNuevaTarea {
                tarea_padre_id: Some("T-101-1".into()),
                ..datos_base("Icono de casilla activa")
            },
            "2026-11-15T15:00:02.000Z",
            HOY,
        )
        .unwrap();
        assert_eq!(nieto.id, "T-101-1-1");

        // Hasta el 8° nivel también, para cualquier rol.
        let mut padre = nieto.id;
        for _ in 6..=crate::ramas::MAX_NIVELES {
            padre = crear(
                c,
                &dev,
                &DatosNuevaTarea {
                    tarea_padre_id: Some(padre),
                    ..datos_base("Más adentro")
                },
                "2026-11-15T15:00:03.000Z",
                HOY,
            )
            .unwrap()
            .id;
        }
        assert_eq!(padre, "T-101-1-1-1-1-1");

        // Un nivel más (9°) se rechaza.
        let err = crear(
            c,
            &dev,
            &DatosNuevaTarea {
                tarea_padre_id: Some(padre),
                ..datos_base("Demasiado profundo")
            },
            AHORA,
            HOY,
        )
        .unwrap_err();
        assert_eq!(err.codigo(), "validacion");

        // B sincroniza el evento compuesto y los cuatro individuales.
        let r = e.sincronizar_b();
        assert_eq!(r.aplicados, 5);
        assert_eq!(
            listar(e.db_b.conexion()).unwrap(),
            listar(e.db_a.conexion()).unwrap()
        );
    }

    #[test]
    fn editar_tarea_permite_al_creador_sobre_su_pendiente_y_a_lider_o_admin() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let tester = AutorTarea {
            email: TESTER,
            rol: Rol::Tester,
        };
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };

        let t = crear(c, &dev, &datos_base(" Combate v1 "), AHORA, HOY).unwrap();
        assert!(t.pendiente_aprobacion);

        // El creador puede editar su tarea mientras sigue pendiente.
        let editada = editar(
            c,
            &dev,
            &t.id,
            &CambiosTarea {
                titulo: Some("Combate v2".into()),
                detalles: Some("Ajustado por el creador".into()),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap();
        assert_eq!(editada.titulo, "Combate v2");
        assert_eq!(editada.detalles, "Ajustado por el creador");

        // Otro Desarrollador/Tester NO puede editar la tarea ajena.
        let err = editar(
            c,
            &tester,
            &t.id,
            &CambiosTarea {
                titulo: Some("Intento ajeno".into()),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap_err();
        assert_eq!(err.codigo(), "sin_permiso");

        // No se puede cambiar directamente de un sprint a otro sin quitarla primero.
        let err_sprint = editar(
            c,
            &lider,
            &t.id,
            &CambiosTarea {
                sprint_id: Some(Some("S-2".into())),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap_err();
        assert_eq!(err_sprint.codigo(), "validacion");

        // Quitarla del sprint (`Some(None)`) y luego asignarla a otro sí vale.
        editar(
            c,
            &lider,
            &t.id,
            &CambiosTarea {
                sprint_id: Some(None),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap();
        let con_s2 = editar(
            c,
            &lider,
            &t.id,
            &CambiosTarea {
                sprint_id: Some(Some("S-2".into())),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap();
        assert_eq!(con_s2.sprint_id.as_deref(), Some("S-2"));

        // Cuando la tarea ya NO está pendiente de aprobación, el creador ya no
        // puede usar `editar_tarea` directo (tendrá que usar `proponer_edicion`, #102);
        // un Líder/Admin sí puede.
        let mut aprobada = con_s2;
        aprobada.pendiente_aprobacion = false;
        db_tareas::actualizar(c, &aprobada).unwrap();

        let err_creador = editar(
            c,
            &dev,
            &t.id,
            &CambiosTarea {
                titulo: Some("Cambio directo tras aprobar".into()),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap_err();
        assert_eq!(err_creador.codigo(), "sin_permiso");

        let por_lider = editar(
            c,
            &lider,
            &t.id,
            &CambiosTarea {
                titulo: Some("Ajuste del Líder".into()),
                ..Default::default()
            },
            AHORA,
        )
        .unwrap();
        assert_eq!(por_lider.titulo, "Ajuste del Líder");
    }

    #[test]
    fn mover_tarea_cumple_reglas_y_viaja_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let ts = "2026-12-30T15:00:01.000Z";
        let nueva = |autor: &AutorTarea<'_>, titulo: &str, padre: Option<&str>| {
            let mut d = datos_base(titulo);
            d.tarea_padre_id = padre.map(str::to_string);
            crear(c, autor, &d, ts, HOY).unwrap().id
        };
        let poner = |id: &str, estado: EstadoTarea| {
            let mut t = db_tareas::obtener(c, id).unwrap();
            t.estado = estado;
            db_tareas::actualizar(c, &t).unwrap();
        };
        let error = |autor: &AutorTarea<'_>, id: &str, padre: &str| {
            mover(c, autor, id, padre, ts).unwrap_err().to_string()
        };

        let general = nueva(&lider, "Objetos", None);
        let suelta = nueva(&lider, "Martillo", None);
        let hija = nueva(&lider, "Mango", Some(&suelta));

        // Se mueve con su subtarea, conserva el id y la otra máquina queda igual.
        let r = mover(c, &lider, &suelta, &general, ts).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, suelta);
        assert_eq!(r[0].tarea_padre_id.as_deref(), Some(general.as_str()));
        assert_eq!(e.sincronizar_b().descartados, 0);
        assert_eq!(listar(e.db_b.conexion()).unwrap(), listar(c).unwrap());

        // Ya está ahí, ciclos y en sí misma.
        assert!(error(&lider, &suelta, &general).contains("ya es subtarea"));
        assert!(error(&lider, &general, &hija).contains("dentro de sí misma"));
        assert!(error(&lider, &general, &general).contains("dentro de sí misma"));

        // Estados: la movida solo por hacer; la que recibe, ni en revisión ni terminada.
        let otra = nueva(&lider, "Clavos", None);
        for estado in [
            EstadoTarea::EnProduccion,
            EstadoTarea::EnRevision,
            EstadoTarea::Terminada,
        ] {
            poner(&otra, estado);
            assert!(error(&lider, &otra, &general).contains("sin asignar o por hacer"));
        }
        poner(&otra, EstadoTarea::PorHacer);
        for estado in [EstadoTarea::EnRevision, EstadoTarea::Terminada] {
            poner(&general, estado);
            assert!(error(&lider, &otra, &general).contains("no puede recibir"));
        }
        poner(&general, EstadoTarea::EnProduccion);
        mover(c, &lider, &otra, &general, ts).unwrap();
        assert_eq!(
            db_tareas::obtener(c, &general).unwrap().estado,
            EstadoTarea::EnProduccion
        );

        // Al salir de una general, esa se recalcula y vuelve en la respuesta.
        let destino = nueva(&lider, "Destino", None);
        poner(&suelta, EstadoTarea::EnRevision);
        let r = mover(c, &lider, &otra, &destino, ts).unwrap();
        assert_eq!(r[1].id, general);
        assert_eq!(r[1].estado, EstadoTarea::EnRevision);

        // Permiso: quien no es Líder ni Administrador, solo lo suyo pendiente de aprobar.
        assert!(matches!(
            mover(c, &dev, &destino, &otra, ts),
            Err(Error::SinPermiso)
        ));
        let suya = nueva(&dev, "Mía", None);
        mover(c, &dev, &suya, &destino, ts).unwrap();
    }

    #[test]
    fn mover_tarea_respeta_el_limite_de_niveles_y_al_colaborador_externo() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let ts = "2026-12-30T15:00:01.000Z";
        let cadena = |largo: usize| {
            let mut ids: Vec<String> = Vec::new();
            for i in 0..largo {
                let mut d = datos_base(&format!("N{i}"));
                d.tarea_padre_id = ids.last().cloned();
                ids.push(crear(c, &lider, &d, ts, HOY).unwrap().id);
            }
            ids
        };
        // Caben MAX_ANCESTROS_TAREA + 1 tareas seguidas.
        let larga = cadena(MAX_ANCESTROS_TAREA);
        let dos = cadena(2);
        let ultimo = larga.last().unwrap();
        assert!(mover(c, &lider, &dos[0], ultimo, ts)
            .unwrap_err()
            .to_string()
            .contains("8 niveles"));
        mover(c, &lider, &dos[0], &larga[larga.len() - 2], ts).unwrap();

        let externa = cadena(1).remove(0);
        let mut t = db_tareas::obtener(c, &externa).unwrap();
        t.asignado_a = Some(COLAB.into());
        db_tareas::actualizar(c, &t).unwrap();
        assert!(mover(c, &lider, &externa, &larga[0], ts)
            .unwrap_err()
            .to_string()
            .contains("colaborador externo"));
    }

    fn simular_ramas_cadena(cadena: &[TareaDeCadena]) -> Resultado<Vec<(String, Rama)>> {
        let mut padre: Option<String> = None;
        let mut creadas = Vec::new();
        for (i, paso) in cadena.iter().enumerate() {
            let ruta = match paso.rama {
                Some(ref r) => r.clone(),
                None => {
                    let r = crate::ramas::ruta_rama_nueva(
                        padre.as_deref(),
                        &crate::ramas::nombre_rama(&paso.id, &paso.titulo)?,
                    )?;
                    creadas.push((
                        paso.id.clone(),
                        Rama {
                            id: 100 + i as i64,
                            name: r.clone(),
                            head_changeset: 50 + i as i64,
                        },
                    ));
                    r
                }
            };
            padre = Some(ruta);
        }
        Ok(creadas)
    }

    #[test]
    fn tomar_subtarea_crea_rama_del_padre_sin_asignarlo_y_viaja_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let tester = AutorTarea {
            email: TESTER,
            rol: Rol::Tester,
        };

        // Crea T-101 con dos subtareas T-101-1 y T-101-2 (ninguna tiene rama todavía).
        crear_con_subtareas(
            c,
            &dev,
            &DatosNuevaTareaConSubtareas {
                titulo: "IA de enemigo".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![
                    DatosSubtareaNueva {
                        tipo: TipoTarea::Animacion,
                        titulo: "Caminar".into(),
                        detalles: String::new(),
                    },
                    DatosSubtareaNueva {
                        tipo: TipoTarea::Audio,
                        titulo: "Rugido".into(),
                        detalles: String::new(),
                    },
                ],
            },
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();

        // Dev toma T-101-1: T-101 recibe `rama_asociada` y `modo_trabajo = Rama`, pero NO responsable;
        // T-101-1 recibe además `asignado_a = dev`.
        let actualizadas = tomar(
            c,
            &dev,
            "T-101-1",
            simular_ramas_cadena,
            "2026-11-15T15:00:02.000Z",
        )
        .unwrap();
        assert_eq!(actualizadas.len(), 2);
        let padre = &actualizadas[0];
        let hija = &actualizadas[1];
        assert_eq!(padre.id, "T-101");
        assert_eq!(
            padre.rama_asociada.as_deref(),
            Some("/main/dev/T-101-ia-de-enemigo")
        );
        assert_eq!(padre.modo_trabajo.as_deref(), Some(MODO_RAMA));
        assert_eq!(padre.asignado_a, None, "el padre no recibe responsable");
        assert_eq!(padre.ultimo_changeset_visto, Some(50));

        assert_eq!(hija.id, "T-101-1");
        assert_eq!(hija.asignado_a.as_deref(), Some(DEV));
        assert_eq!(hija.modo_trabajo.as_deref(), Some(MODO_RAMA));
        assert_eq!(
            hija.rama_asociada.as_deref(),
            Some("/main/dev/T-101-ia-de-enemigo/T-101-1-caminar")
        );
        assert_eq!(hija.ultimo_changeset_visto, Some(51));

        // Intentar volver a tomar T-101-1 ya tomada se rechaza.
        let err = tomar(
            c,
            &tester,
            "T-101-1",
            simular_ramas_cadena,
            "2026-11-15T15:00:03.000Z",
        )
        .unwrap_err();
        assert_eq!(err.codigo(), "validacion");

        // Tester toma T-101-2: el padre ya tiene rama, solo se crea la de T-101-2.
        let segunda = tomar(
            c,
            &tester,
            "T-101-2",
            simular_ramas_cadena,
            "2026-11-15T15:00:04.000Z",
        )
        .unwrap();
        assert_eq!(segunda.len(), 2);
        assert_eq!(segunda[1].asignado_a.as_deref(), Some(TESTER));
        assert_eq!(
            segunda[1].rama_asociada.as_deref(),
            Some("/main/dev/T-101-ia-de-enemigo/T-101-2-rugido")
        );

        // Máquina B sincroniza y llega exactamente al mismo estado.
        let r = e.sincronizar_b();
        assert_eq!(r.aplicados, 3);
        assert_eq!(r.descartados, 0);
        assert_eq!(
            listar(e.db_b.conexion()).unwrap(),
            listar(e.db_a.conexion()).unwrap()
        );
    }

    #[test]
    fn colaborador_externo_solo_toma_tareas_individuales() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let colab = AutorTarea {
            email: COLAB,
            rol: Rol::ColaboradorExterno,
        };

        // T-101 con subtarea T-101-1, y T-102 individual.
        crear_con_subtareas(
            c,
            &lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Tarea grande".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![DatosSubtareaNueva {
                    tipo: TipoTarea::Audio,
                    titulo: "Subtarea".into(),
                    detalles: String::new(),
                }],
            },
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();
        crear(
            c,
            &lider,
            &datos_base("Modelo 3D suelto"),
            "2026-11-15T15:00:02.000Z",
            HOY,
        )
        .unwrap();

        // Colaborador externo NO puede tomar la tarea con subtareas (T-101) ni la subtarea (T-101-1).
        for id in ["T-101", "T-101-1"] {
            let err = tomar(
                c,
                &colab,
                id,
                simular_ramas_cadena,
                "2026-11-15T15:00:03.000Z",
            )
            .unwrap_err();
            assert_eq!(err.codigo(), "validacion");
            assert!(err.to_string().contains("individuales"), "{err}");
        }

        // Sí puede tomar la tarea individual (T-102).
        let tomada = tomar(
            c,
            &colab,
            "T-102",
            simular_ramas_cadena,
            "2026-11-15T15:00:04.000Z",
        )
        .unwrap();
        assert_eq!(tomada.len(), 1);
        assert_eq!(tomada[0].asignado_a.as_deref(), Some(COLAB));

        // Si alguien suelta a mano en `ops/` un evento `tomar_tarea` de Colaborador externo
        // sobre una subtarea, al sincronizar se descarta.
        let mut falso = Evento::nuevo(
            "tomar_tarea",
            Some("T-101-1"),
            COLAB,
            serde_json::to_value(PayloadTomarTarea {
                id: "T-101-1".into(),
                asignado_a: COLAB.into(),
                rama_asociada: "/main/dev/T-101-tarea-grande/T-101-1-subtarea".into(),
                ultimo_changeset_visto: Some(10),
                ramas_ancestros: vec![RamaAncestro {
                    id: "T-101".into(),
                    rama_asociada: "/main/dev/T-101-tarea-grande".into(),
                    ultimo_changeset_visto: Some(9),
                }],
            })
            .unwrap(),
        );
        falso.timestamp = "2026-11-15T15:00:05.000Z".into();
        crate::eventos::servidor_de_prueba::agregar(&falso);

        let r = e.sincronizar_b();
        assert_eq!(r.aplicados, 3);
        assert_eq!(r.descartados, 1, "el evento falso se descarta");
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-101-1")
                .unwrap()
                .asignado_a,
            None
        );
    }

    /// Doble toma por el servidor (#239): manda el `orden` del servidor, no el reloj de cada PC. B toma
    /// con un reloj **más tardío** pero su toma **llega antes** al servidor, así que gana B en las dos
    /// máquinas y al perdedor le llega el aviso accionable. (Con `ops/`, hasta #244, habría ganado A.)
    #[test]
    fn doble_toma_por_el_servidor_gana_la_que_llego_antes() {
        use crate::db::configuracion::{self, CLAVE_PROYECTO_SERVIDOR};
        use crate::eventos::{bandeja, recepcion};
        use std::cell::RefCell;

        const PROYECTO: &str = "11111111-2222-4333-8444-555555555555";
        let e = Escenario::nuevo();
        for db in [&e.db_a, &e.db_b] {
            configuracion::guardar(
                db.conexion(),
                CLAVE_PROYECTO_SERVIDOR,
                PROYECTO,
                ADMIN,
                AHORA,
            )
            .unwrap();
        }
        // El "servidor": numera lo que le llega y le pone su hora.
        let servidor: RefCell<Vec<recepcion::FilaServidor>> = RefCell::new(Vec::new());
        let subir = |db: &Db, autor: &str| {
            bandeja::subir(
                |f| f(db.conexion()),
                |filas| {
                    let mut srv = servidor.borrow_mut();
                    for f in filas.as_array().unwrap() {
                        let orden = srv.len() as i64 + 1;
                        srv.push(recepcion::FilaServidor {
                            orden,
                            id: f["id"].as_str().unwrap().into(),
                            tipo: f["tipo"].as_str().unwrap().into(),
                            tarea_id: f["tarea_id"].as_str().map(String::from),
                            autor: autor.into(),
                            payload: f["payload"].clone(),
                            recibido_en: format!("2026-11-15T15:01:{orden:02}.000Z"),
                        });
                    }
                    Ok(())
                },
            )
            .unwrap()
        };
        let recibir = |db: &Db| {
            recepcion::bajar(
                |f| f(db.conexion()),
                PROYECTO,
                |desde| {
                    Ok(servidor
                        .borrow()
                        .iter()
                        .filter(|f| f.orden > desde)
                        .cloned()
                        .collect())
                },
                |ids| {
                    Ok(ids
                        .iter()
                        .map(|id| (id.clone(), id.replace("uuid-", "") + "@virustf.dev"))
                        .collect())
                },
            )
            .unwrap();
            recepcion::aplicar(
                db.conexion(),
                PROYECTO,
                None,
                Utc::now(),
                lectura::aplicar_evento,
                |_| Ok(false),
            )
            .unwrap()
        };
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let tester = AutorTarea {
            email: TESTER,
            rol: Rol::Tester,
        };
        let rama = |id: i64, nombre: &str| {
            let nombre = nombre.to_string();
            move |_: &[TareaDeCadena]| {
                Ok(vec![(
                    "T-101".to_string(),
                    Rama {
                        id,
                        name: nombre.clone(),
                        head_changeset: 50,
                    },
                )])
            }
        };

        // A crea T-101, la sube y B la recibe del servidor.
        crear(
            e.db_a.conexion(),
            &dev,
            &datos_base("Colisión"),
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();
        subir(&e.db_a, "uuid-dev");
        assert_eq!(recibir(&e.db_b).aplicados, 1);

        // B toma con reloj 15:00:05 y sube primero; A toma con reloj 15:00:02 y sube después.
        tomar(
            e.db_b.conexion(),
            &tester,
            "T-101",
            rama(202, "/main/dev/T-101-colision-b"),
            "2026-11-15T15:00:05.000Z",
        )
        .unwrap();
        subir(&e.db_b, "uuid-tester");
        tomar(
            e.db_a.conexion(),
            &dev,
            "T-101",
            rama(201, "/main/dev/T-101-colision-a"),
            "2026-11-15T15:00:02.000Z",
        )
        .unwrap();
        subir(&e.db_a, "uuid-dev");

        let sync_a = recibir(&e.db_a);
        let sync_b = recibir(&e.db_b);
        assert_eq!(sync_a.aplicados, 1, "A revierte su toma local a B");
        assert_eq!(
            sync_b.descartados, 1,
            "la toma de A llegó después: se descarta"
        );

        for db in [&e.db_a, &e.db_b] {
            let t = db_tareas::obtener(db.conexion(), "T-101").unwrap();
            assert_eq!(t.asignado_a.as_deref(), Some(TESTER));
            assert_eq!(
                t.rama_asociada.as_deref(),
                Some("/main/dev/T-101-colision-b")
            );
            let notifs_dev = notificaciones::de_usuario(db.conexion(), DEV).unwrap();
            assert_eq!(notifs_dev.len(), 1);
            assert!(notifs_dev[0].accionable);
        }
    }

    /// Si la toma propia todavía no salió de la bandeja, llegará al servidor después de la ajena que acaba
    /// de bajar: gana la ajena (#239).
    #[test]
    fn doble_toma_por_el_servidor_con_la_propia_aun_en_la_bandeja() {
        use crate::db::configuracion::{self, CLAVE_PROYECTO_SERVIDOR};
        use crate::eventos::recepcion;

        const PROYECTO: &str = "11111111-2222-4333-8444-555555555555";
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        configuracion::guardar(c, CLAVE_PROYECTO_SERVIDOR, PROYECTO, ADMIN, AHORA).unwrap();
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let creada = crear(
            c,
            &dev,
            &datos_base("Colisión"),
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();
        // A toma la tarea; su evento queda en la bandeja (sin subir).
        tomar(
            c,
            &dev,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 201,
                        name: "/main/dev/T-101-colision-a".into(),
                        head_changeset: 50,
                    },
                )])
            },
            "2026-11-15T15:00:02.000Z",
        )
        .unwrap();
        // Del servidor baja la creación (la propia, ya aplicada) y la toma de TESTER.
        let id_crear: String = c
            .query_row(
                "SELECT id FROM bandeja_salida WHERE tipo = 'crear_tarea'",
                [],
                |f| f.get(0),
            )
            .unwrap();
        let toma_tester = serde_json::json!({
            "id": "T-101", "asignado_a": TESTER, "rama_asociada": "/main/dev/T-101-colision-b",
            "ultimo_changeset_visto": 50
        });
        let filas = [
            recepcion::FilaServidor {
                orden: 1,
                id: id_crear,
                tipo: "crear_tarea".into(),
                tarea_id: Some(creada.id.clone()),
                autor: "uuid-dev".into(),
                payload: serde_json::json!({}),
                recibido_en: "2026-11-15T15:01:01.000Z".into(),
            },
            recepcion::FilaServidor {
                orden: 2,
                id: "toma-tester".into(),
                tipo: "tomar_tarea".into(),
                tarea_id: Some("T-101".into()),
                autor: "uuid-tester".into(),
                payload: toma_tester,
                recibido_en: "2026-11-15T15:01:02.000Z".into(),
            },
        ];
        recepcion::bajar(
            |f| f(c),
            PROYECTO,
            |desde| Ok(filas.iter().filter(|f| f.orden > desde).cloned().collect()),
            |ids| {
                Ok(ids
                    .iter()
                    .map(|id| (id.clone(), id.replace("uuid-", "") + "@virustf.dev"))
                    .collect())
            },
        )
        .unwrap();
        let r = recepcion::aplicar(
            c,
            PROYECTO,
            None,
            Utc::now(),
            lectura::aplicar_evento,
            |_| Ok(false),
        )
        .unwrap();
        assert_eq!(r.aplicados, 1);
        let t = db_tareas::obtener(c, "T-101").unwrap();
        assert_eq!(t.asignado_a.as_deref(), Some(TESTER));
    }

    #[test]
    fn doble_toma_con_changesets_no_revierte_y_avisa_a_ambos_y_lider_admin() {
        let e = Escenario::nuevo();
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let tester = AutorTarea {
            email: TESTER,
            rol: Rol::Tester,
        };

        crear(
            e.db_a.conexion(),
            &dev,
            &datos_base("Colisión con commits"),
            "2026-11-15T15:00:01.000Z",
            HOY,
        )
        .unwrap();
        assert_eq!(e.sincronizar_b().aplicados, 1);

        tomar(
            e.db_b.conexion(),
            &tester,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 302,
                        name: "/main/dev/T-101-con-commits-b".into(),
                        head_changeset: 50,
                    },
                )])
            },
            "2026-11-15T15:00:05.000Z",
        )
        .unwrap();

        tomar(
            e.db_a.conexion(),
            &dev,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 301,
                        name: "/main/dev/T-101-con-commits-a".into(),
                        head_changeset: 50,
                    },
                )])
            },
            "2026-11-15T15:00:02.000Z",
        )
        .unwrap();

        let ahora = DateTime::parse_from_rfc3339("2026-11-15T15:10:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let sync_b =
            crate::eventos::servidor_de_prueba::entregar_con(e.db_b.conexion(), ahora, |_| {
                Ok(true)
            })
            .unwrap();
        assert_eq!(sync_b.aplicados, 0, "con changesets no revierte en local");
        assert_eq!(sync_b.descartados, 1);

        // No se revirtió en B.
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-101")
                .unwrap()
                .asignado_a
                .as_deref(),
            Some(TESTER)
        );
        // Se avisó a ambos, al Líder y al Administrador (no al Colaborador externo).
        for correo in [DEV, TESTER, LIDER, ADMIN] {
            let notifs: Vec<_> = notificaciones::de_usuario(e.db_b.conexion(), correo)
                .unwrap()
                .into_iter()
                .filter(|n| n.tipo == TipoNotificacion::Advertencia)
                .collect();
            assert_eq!(notifs.len(), 1, "falta notificación para {correo}");
            assert!(!notifs[0].accionable);
            assert!(notifs[0].cuerpo.contains("T-101"));
        }
        assert!(notificaciones::de_usuario(e.db_b.conexion(), COLAB)
            .unwrap()
            .is_empty());
    }

    /// **Prueba en el entorno real** (CLAUDE.md): entra de verdad al repositorio
    /// `BranchBoard-Pruebas/BranchBoard-Pruebas@MiguelM17@unity` en un workspace
    /// temporal (`cm workspace create` + `entrar_en`), configura una subcarpeta
    /// en OneDrive/Drive (`BB_PRUEBA_CARPETA_COMPARTIDA`), da de alta a un
    /// Desarrollador y un Líder, crea una tarea general con subtareas (como
    /// Desarrollador → nace pendiente de aprobación), la edita siendo su creador,
    /// el Líder crea otra tarea (nace aprobada), y una segunda máquina B sincroniza
    /// desde OneDrive y `listar` devuelve exactamente las mismas tareas en ambas
    /// máquinas. Al terminar borra el workspace temporal y la subcarpeta de OneDrive.
    ///
    /// ```text
    /// BB_PRUEBA_ORG=MiguelM17 BB_PRUEBA_REPO=BranchBoard-Pruebas/BranchBoard-Pruebas \
    ///   BB_PRUEBA_CARPETA_COMPARTIDA=C:\Users\<tú>\OneDrive \
    ///   cargo test --lib entorno_real_crear_editar_y_listar_tareas -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_crear_editar_y_listar_tareas_por_ops() {
        use crate::cm::Comando;
        use crate::comandos::acceso::entrar_como_dueno_en;
        use crate::comandos::datos::carpeta_abierta;
        use crate::estado::AppState;

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let nube_tmp = tempfile::tempdir().unwrap();
        let nube = nube_tmp.path().to_path_buf();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let compartida = nube.join(format!("BranchBoard-prueba-95-{sufijo}"));
        std::fs::create_dir_all(&compartida).unwrap();

        let estado_a = AppState::default();
        let ws_a = tempfile::tempdir().unwrap();
        let datos_a = tempfile::tempdir().unwrap();
        let maquina_b = tempfile::tempdir().unwrap();
        let ruta_ws = ws_a.path().to_string_lossy().to_string();

        Comando::cm()
            .args(["workspace", "create"])
            .arg(format!("bb-prueba-95-{sufijo}"))
            .arg(&ruta_ws)
            .arg(format!("rep:{repo}@{org}@unity"))
            .exigir_exito(&estado_a)
            .unwrap();

        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Máquina A entra de verdad a BranchBoard-Pruebas como Administrador dueño del repo.
            entrar_como_dueno_en(&estado_a, datos_a.path(), ws_a.path()).unwrap();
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

            estado_a
                .con_db(|db_a| {
                    Ok::<_, crate::error::Error>({
                        let u = crate::identidad::equipo::alta_de_prueba(
                            db_a.conexion(),
                            DEV,
                            Rol::Desarrollador,
                            HOY,
                        );
                        crate::db::usuarios::insertar(db_b.conexion(), &u).unwrap();
                        u
                    })?;
                    Ok::<_, crate::error::Error>({
                        let u = crate::identidad::equipo::alta_de_prueba(
                            db_a.conexion(),
                            LIDER,
                            Rol::Lider,
                            HOY,
                        );
                        crate::db::usuarios::insertar(db_b.conexion(), &u).unwrap();
                        u
                    })?;

                    // 1. El Desarrollador crea una tarea general con 2 subtareas (quedan pendientes).
                    let creadas = crear_con_subtareas(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        &DatosNuevaTareaConSubtareas {
                            titulo: "Menú principal".into(),
                            detalles: "Pantalla de inicio".into(),
                            tipo: TipoTarea::UiInterfaz,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                            subtareas: vec![
                                DatosSubtareaNueva {
                                    tipo: TipoTarea::UiInterfaz,
                                    titulo: "Botones".into(),
                                    detalles: String::new(),
                                },
                                DatosSubtareaNueva {
                                    tipo: TipoTarea::Audio,
                                    titulo: "Música de fondo".into(),
                                    detalles: String::new(),
                                },
                            ],
                        },
                        "2026-11-15T15:00:03.000Z",
                        HOY,
                    )?;
                    assert_eq!(creadas.len(), 3);
                    assert!(creadas.iter().all(|t| t.pendiente_aprobacion));

                    // 2. El mismo Desarrollador edita su tarea pendiente.
                    let editada = editar(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        "T-101",
                        &CambiosTarea {
                            titulo: Some("Menú principal definitivo".into()),
                            detalles: Some("Con opciones de audio y video".into()),
                            ..Default::default()
                        },
                        "2026-11-15T15:00:04.000Z",
                    )?;
                    assert_eq!(editada.titulo, "Menú principal definitivo");

                    // 3. El Líder crea una tarea individual (nace aprobada).
                    let del_lider = crear(
                        db_a.conexion(),
                        &AutorTarea {
                            email: LIDER,
                            rol: Rol::Lider,
                        },
                        &DatosNuevaTarea {
                            titulo: "Iluminación del escenario".into(),
                            detalles: String::new(),
                            tipo: TipoTarea::Modelado3D,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                        },
                        "2026-11-15T15:00:05.000Z",
                        HOY,
                    )?;
                    assert_eq!(del_lider.id, "T-102");
                    assert!(!del_lider.pendiente_aprobacion);
                    Ok(())
                })
                .unwrap();

            std::thread::sleep(std::time::Duration::from_secs(2));

            // 4. B sincroniza desde la carpeta compartida en OneDrive y obtiene la misma lista.
            let ahora = DateTime::parse_from_rfc3339("2026-11-15T15:05:00.000Z")
                .unwrap()
                .with_timezone(&Utc);
            let sync_b =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            println!("B sincroniza tareas por el servidor de prueba: {sync_b:?}");
            // Las 3 altas de tareas (desde #243 los usuarios ya no viajan por `ops/`: B los tiene de antes).
            assert_eq!(sync_b.aplicados, 3);
            assert_eq!(sync_b.descartados, 0);

            let tareas_a = estado_a.con_db(|db_a| listar(db_a.conexion())).unwrap();
            let tareas_b = listar(db_b.conexion()).unwrap();
            assert_eq!(tareas_b, tareas_a);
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

    /// **Prueba en el entorno real** (CLAUDE.md, issue #96): entra al repositorio
    /// real `BranchBoard-Pruebas/BranchBoard-Pruebas@MiguelM17@unity`, crea una
    /// tarea general con una subtarea, llama a `comandos::tareas::tomar_en` sobre
    /// la subtarea (`T-101-1`), verifica que:
    /// 1. Se crearon en Unity VC tanto la rama del padre como la de la subtarea,
    ///    partiendo de la cabeza actual de `/main/dev`, con el comentario armado
    ///    por el backend (`Rama de <id>: <título>`).
    /// 2. El workspace local cambió (`cm switch`) a la rama de la subtarea.
    /// 3. El padre quedó con `rama_asociada` y sin `asignado_a`, y la subtarea con
    ///    `asignado_a`, `modo_trabajo = Rama` y `rama_asociada`.
    /// 4. Una segunda máquina B sincroniza desde OneDrive y obtiene las mismas filas.
    ///
    /// Al terminar borra el workspace, las ramas de prueba en Unity VC y la
    /// subcarpeta de OneDrive.
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_tomar_tarea_crea_rama_cambia_workspace_y_sincroniza() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::cm::Comando;
        use crate::comandos::acceso::entrar_como_dueno_en;
        use crate::comandos::datos::carpeta_abierta;
        use crate::comandos::tareas::tomar_en;
        use crate::estado::AppState;

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let repo_cm = format!("{repo}@{org}@unity");
        let nube_tmp = tempfile::tempdir().unwrap();
        let nube = nube_tmp.path().to_path_buf();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let compartida = nube.join(format!("BranchBoard-prueba-96-{sufijo}"));
        std::fs::create_dir_all(&compartida).unwrap();

        let estado_a = AppState::default();
        let ws_a = tempfile::tempdir().unwrap();
        let datos_a = tempfile::tempdir().unwrap();
        let maquina_b = tempfile::tempdir().unwrap();
        let ruta_ws = ws_a.path().to_string_lossy().to_string();
        let mut ramas_creadas: Vec<String> = Vec::new();

        Comando::cm()
            .args(["workspace", "create"])
            .arg(format!("bb-prueba-96-{sufijo}"))
            .arg(&ruta_ws)
            .arg(format!("rep:{repo_cm}"))
            .exigir_exito(&estado_a)
            .unwrap();

        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            entrar_como_dueno_en(&estado_a, datos_a.path(), ws_a.path()).unwrap();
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

            // Crea T-101 con subtarea T-101-1 (con sufijo único para la rama en el repo de pruebas).
            estado_a
                .con_db(|db_a| {
                    crear_con_subtareas(
                        db_a.conexion(),
                        &AutorTarea {
                            email: &admin_fila.email,
                            rol: Rol::Administrador,
                        },
                        &DatosNuevaTareaConSubtareas {
                            titulo: format!("Padre 96 {sufijo}"),
                            detalles: String::new(),
                            tipo: TipoTarea::Scripting,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                            subtareas: vec![DatosSubtareaNueva {
                                tipo: TipoTarea::Animacion,
                                titulo: format!("Hija 96 {sufijo}"),
                                detalles: String::new(),
                            }],
                        },
                        "2026-11-15T15:00:01.000Z",
                        HOY,
                    )
                })
                .unwrap();

            // Toma T-101-1 usando el flujo real (`tomar_en`): API REST + `cm switch` + evento en `ops/`.
            let actualizadas = tomar_en(&estado_a, "T-101-1").unwrap();
            assert_eq!(actualizadas.len(), 2);
            let padre = &actualizadas[0];
            let hija = &actualizadas[1];
            let rama_padre = padre.rama_asociada.clone().expect("padre con rama");
            let rama_hija = hija.rama_asociada.clone().expect("hija con rama");
            ramas_creadas.push(rama_padre.clone());
            ramas_creadas.push(rama_hija.clone());

            assert_eq!(padre.asignado_a, None);
            assert_eq!(padre.modo_trabajo.as_deref(), Some(MODO_RAMA));
            assert_eq!(hija.asignado_a.as_deref(), Some(admin_fila.email.as_str()));
            assert_eq!(hija.modo_trabajo.as_deref(), Some(MODO_RAMA));

            // El workspace local quedó en la rama de la subtarea tomada.
            let ws_actual = rama_actual_workspace(&estado_a, ws_a.path()).unwrap();
            println!("workspace tras tomar_en: {}", ws_actual.rama);
            assert_eq!(ws_actual.rama, rama_hija);

            std::thread::sleep(std::time::Duration::from_secs(2));

            // Máquina B sincroniza desde OneDrive y llega al mismo estado.
            let ahora = DateTime::parse_from_rfc3339("2026-11-16T23:59:59.000Z")
                .unwrap()
                .with_timezone(&Utc);
            let sync_b =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            println!("B sincroniza tomar_tarea por el servidor de prueba: {sync_b:?}");
            assert_eq!(sync_b.aplicados, 2);
            assert_eq!(sync_b.descartados, 0);
            assert_eq!(
                listar(db_b.conexion()).unwrap(),
                estado_a.con_db(|db_a| listar(db_a.conexion())).unwrap()
            );
        }));

        estado_a.cerrar_proyecto();
        let _ = Comando::cm()
            .args(["workspace", "delete"])
            .arg(&ruta_ws)
            .ejecutar(&estado_a);
        for rama in ramas_creadas.iter().rev() {
            let salida = Comando::cm()
                .args(["branch", "delete"])
                .arg(format!("br:{rama}@{repo_cm}"))
                .ejecutar(&estado_a)
                .unwrap();
            println!("borrada rama de prueba {rama}: {}", salida.exito());
        }
        let _ = std::fs::remove_dir_all(&compartida);
        println!("subcarpeta de prueba borrada: {}", !compartida.exists());
        if let Err(p) = resultado {
            std::panic::resume_unwind(p);
        }
    }

    /// **Prueba en el entorno real** (CLAUDE.md, issue #97): contra
    /// `BranchBoard-Pruebas` + `OneDrive`:
    /// 1. Crea dos ramas reales para la misma tarea (ganador y perdedor sin
    ///    changesets). Al sincronizar la doble toma via `revisar_y_cerrar_rama_perdedor`,
    ///    la rama huérfana se borra del servidor, la toma vuelve al ganador y el
    ///    perdedor recibe la notificación `"Volver mi workspace a dev"`.
    /// 2. Crea otras dos ramas, hace un `cm checkin` real en la del perdedor y
    ///    sincroniza: la rama NO se borra, la toma NO se revierte y se avisa a
    ///    ambos y al Administrador.
    ///
    /// Al terminar borra workspace, ramas (con `--delete-changesets`) y carpeta
    /// de OneDrive.
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_doble_toma_resuelve_sin_y_con_changesets() {
        use crate::cm::Comando;
        use crate::comandos::acceso::entrar_como_dueno_en;
        use crate::comandos::datos::carpeta_abierta;
        use crate::comandos::eventos::revisar_y_cerrar_rama_perdedor;
        use crate::estado::AppState;

        use crate::ramas::{cambiar_a_rama, crear_rama_tarea, RAMA_DEV};
        use crate::servidor::{conectar, LlaveroSistema};

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let repo_cm = format!("{repo}@{org}@unity");
        let nube_tmp = tempfile::tempdir().unwrap();
        let nube = nube_tmp.path().to_path_buf();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let compartida = nube.join(format!("BranchBoard-prueba-97-{sufijo}"));
        std::fs::create_dir_all(&compartida).unwrap();

        let estado_a = AppState::default();
        let ws_a = tempfile::tempdir().unwrap();
        let datos_a = tempfile::tempdir().unwrap();
        let maquina_b = tempfile::tempdir().unwrap();
        let ruta_ws = ws_a.path().to_string_lossy().to_string();
        let mut ramas_creadas: Vec<String> = Vec::new();

        Comando::cm()
            .args(["workspace", "create"])
            .arg(format!("bb-prueba-97-{sufijo}"))
            .arg(&ruta_ws)
            .arg(format!("rep:{repo_cm}"))
            .exigir_exito(&estado_a)
            .unwrap();

        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            entrar_como_dueno_en(&estado_a, datos_a.path(), ws_a.path()).unwrap();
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

            let cliente = conectar(&estado_a, &LlaveroSistema, &admin_fila.email, &org).unwrap();

            // Alta de DEV en A y creación de T-101 y T-102.
            estado_a
                .con_db(|db_a| {
                    Ok::<_, crate::error::Error>({
                        let u = crate::identidad::equipo::alta_de_prueba(
                            db_a.conexion(),
                            DEV,
                            Rol::Desarrollador,
                            HOY,
                        );
                        crate::db::usuarios::insertar(db_b.conexion(), &u).unwrap();
                        u
                    })?;
                    crear(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        &datos_base("Doble sin commits"),
                        "2026-11-15T15:00:02.000Z",
                        HOY,
                    )?;
                    crear(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        &datos_base("Doble con commits"),
                        "2026-11-15T15:00:03.000Z",
                        HOY,
                    )?;
                    Ok(())
                })
                .unwrap();

            // B ya tiene el equipo; recibe los dos eventos de creación de tareas.
            let ahora = DateTime::parse_from_rfc3339("2026-11-16T23:59:59.000Z")
                .unwrap()
                .with_timezone(&Utc);
            let sync_init =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            assert_eq!(sync_init.aplicados, 2);

            // --- CASO 1: Sin changesets en la rama del perdedor (T-101) ---
            let rama_g1 =
                crear_rama_tarea(&cliente, &repo, None, "T-101", &format!("gana-{sufijo}"))
                    .unwrap();
            ramas_creadas.push(rama_g1.name.clone());
            let rama_p1 =
                crear_rama_tarea(&cliente, &repo, None, "T-101", &format!("pierde-{sufijo}"))
                    .unwrap();
            ramas_creadas.push(rama_p1.name.clone());

            // A llega primero al servidor, aunque su reloj marque una hora posterior.
            estado_a
                .con_db(|db_a| {
                    tomar(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        "T-101",
                        |_| Ok(vec![("T-101".into(), rama_g1.clone())]),
                        "2026-11-15T15:00:10.000Z",
                    )
                    .map(|_| ())
                })
                .unwrap();

            // B toma en su base antes de recibir A; llega después al servidor.
            tomar(
                db_b.conexion(),
                &AutorTarea {
                    email: &admin_fila.email,
                    rol: Rol::Administrador,
                },
                "T-101",
                |_| Ok(vec![("T-101".into(), rama_p1.clone())]),
                "2026-11-15T15:00:05.000Z",
            )
            .unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            let sync_b1 =
                crate::eventos::servidor_de_prueba::entregar_con(db_b.conexion(), ahora, |info| {
                    revisar_y_cerrar_rama_perdedor(&estado_a, &admin_fila.email, info)
                })
                .unwrap();
            println!("Caso 1 (sin changesets) B sync: {sync_b1:?}");
            assert_eq!(sync_b1.aplicados, 1);
            assert!(
                cliente.rama(&repo, &rama_p1.name).unwrap().is_none(),
                "la rama perdedora sin changesets se cerró en Unity VC"
            );
            assert_eq!(
                db_tareas::obtener(db_b.conexion(), "T-101")
                    .unwrap()
                    .asignado_a
                    .as_deref(),
                Some(DEV)
            );
            assert_eq!(
                notificaciones::de_usuario(db_b.conexion(), &admin_fila.email)
                    .unwrap()
                    .into_iter()
                    .filter(|n| n.tipo == TipoNotificacion::Advertencia)
                    .count(),
                1
            );

            // --- CASO 2: Con changeset real en la rama del perdedor (T-102) ---
            let rama_g2 =
                crear_rama_tarea(&cliente, &repo, None, "T-102", &format!("gana2-{sufijo}"))
                    .unwrap();
            ramas_creadas.push(rama_g2.name.clone());
            let rama_p2 =
                crear_rama_tarea(&cliente, &repo, None, "T-102", &format!("pierde2-{sufijo}"))
                    .unwrap();
            ramas_creadas.push(rama_p2.name.clone());

            // Hacemos un check-in real en rama_p2.
            cambiar_a_rama(&estado_a, ws_a.path(), &rama_p2.name).unwrap();
            let archivo = ws_a.path().join(format!("prueba-97-{sufijo}.txt"));
            std::fs::write(&archivo, "cambio real").unwrap();
            Comando::cm()
                .arg("add")
                .arg(archivo.to_string_lossy().to_string())
                .en(ws_a.path())
                .exigir_exito(&estado_a)
                .unwrap();
            Comando::cm()
                .args(["checkin", "-c", "Check-in prueba #97"])
                .arg(archivo.to_string_lossy().to_string())
                .en(ws_a.path())
                .exigir_exito(&estado_a)
                .unwrap();
            cambiar_a_rama(&estado_a, ws_a.path(), RAMA_DEV).unwrap();

            // A llega primero; B conserva su rama con trabajo real al recibir esa toma.
            estado_a
                .con_db(|db_a| {
                    tomar(
                        db_a.conexion(),
                        &AutorTarea {
                            email: DEV,
                            rol: Rol::Desarrollador,
                        },
                        "T-102",
                        |_| Ok(vec![("T-102".into(), rama_g2.clone())]),
                        "2026-11-15T15:00:20.000Z",
                    )
                    .map(|_| ())
                })
                .unwrap();

            tomar(
                db_b.conexion(),
                &AutorTarea {
                    email: &admin_fila.email,
                    rol: Rol::Administrador,
                },
                "T-102",
                |_| Ok(vec![("T-102".into(), rama_p2.clone())]),
                "2026-11-15T15:00:15.000Z",
            )
            .unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            let sync_b2 =
                crate::eventos::servidor_de_prueba::entregar_con(db_b.conexion(), ahora, |info| {
                    revisar_y_cerrar_rama_perdedor(&estado_a, &admin_fila.email, info)
                })
                .unwrap();
            println!("Caso 2 (con changeset) B sync: {sync_b2:?}");
            assert_eq!(sync_b2.descartados, 1);
            assert!(
                cliente.rama(&repo, &rama_p2.name).unwrap().is_some(),
                "con changesets reales la rama NO se borra"
            );
            assert_eq!(
                db_tareas::obtener(db_b.conexion(), "T-102")
                    .unwrap()
                    .asignado_a
                    .as_deref(),
                Some(admin_fila.email.as_str())
            );
            assert_eq!(
                notificaciones::de_usuario(db_b.conexion(), DEV)
                    .unwrap()
                    .len(),
                1
            );
        }));

        estado_a.cerrar_proyecto();
        let _ = Comando::cm()
            .args(["workspace", "delete"])
            .arg(&ruta_ws)
            .ejecutar(&estado_a);
        for rama in ramas_creadas.iter().rev() {
            let salida = Comando::cm()
                .args(["branch", "delete", "--delete-changesets"])
                .arg(format!("br:{rama}@{repo_cm}"))
                .ejecutar(&estado_a)
                .unwrap();
            println!("limpieza rama {rama}: {}", salida.exito());
        }
        let _ = std::fs::remove_dir_all(&compartida);
        println!("subcarpeta de prueba borrada: {}", !compartida.exists());
        if let Err(p) = resultado {
            std::panic::resume_unwind(p);
        }
    }

    #[test]
    fn asignar_tarea_valida_permisos_y_genera_notificacion() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let externo = "ext@ejemplo.com";
        for conn in [c, e.db_b.conexion()] {
            usuarios::insertar(
                conn,
                &usuarios::Usuario {
                    email: externo.into(),
                    nombre: "Ext".into(),
                    apellido: "Uno".into(),
                    rol: Rol::ColaboradorExterno,
                    fecha_alta: HOY.into(),
                },
            )
            .unwrap();
        }
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        crear_con_subtareas(
            c,
            &autor_lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Padre con hija".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![DatosSubtareaNueva {
                    tipo: TipoTarea::UiInterfaz,
                    titulo: "Subtarea 1".into(),
                    detalles: String::new(),
                }],
            },
            "2026-11-15T10:00:00Z",
            HOY,
        )
        .unwrap();

        // Desarrollador no puede asignar.
        let err = asignar(
            c,
            &autor_dev,
            "T-101-1",
            DEV,
            |_| unreachable!(),
            "2026-11-15T10:01:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("Líder o Administrador"));

        // No se puede asignar una tarea que tiene subtareas.
        let err = asignar(
            c,
            &autor_lider,
            "T-101",
            DEV,
            |_| unreachable!(),
            "2026-11-15T10:01:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("subtareas"));

        // Colaborador externo no puede recibir una subtarea.
        let err = asignar(
            c,
            &autor_lider,
            "T-101-1",
            externo,
            |_| unreachable!(),
            "2026-11-15T10:01:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("colaborador externo"));

        // Líder asigna T-101-1 a DEV: crea rama del padre y de la hija + notificación.
        let res = asignar(
            c,
            &autor_lider,
            "T-101-1",
            DEV,
            |cadena| {
                assert_eq!(cadena.len(), 2);
                Ok(vec![
                    (
                        "T-101".into(),
                        Rama {
                            id: 1,
                            name: "/main/dev/T-101-padre-con-hija".into(),
                            head_changeset: 10,
                        },
                    ),
                    (
                        "T-101-1".into(),
                        Rama {
                            id: 2,
                            name: "/main/dev/T-101-padre-con-hija/T-101-1-subtarea-1".into(),
                            head_changeset: 11,
                        },
                    ),
                ])
            },
            "2026-11-15T10:02:00Z",
        )
        .unwrap();
        assert_eq!(res[1].asignado_a.as_deref(), Some(DEV));
        assert_eq!(
            res[1].rama_asociada.as_deref(),
            Some("/main/dev/T-101-padre-con-hija/T-101-1-subtarea-1")
        );

        let notis = notificaciones::de_usuario(c, DEV).unwrap();
        assert_eq!(notis.len(), 1);
        assert_eq!(notis[0].tipo, TipoNotificacion::TareaAsignada);
        assert_eq!(notis[0].tarea_id.as_deref(), Some("T-101-1"));

        // Reasignar cuando ya tiene rama no llama a preparar_ramas y conserva la rama.
        let res2 = asignar(
            c,
            &autor_lider,
            "T-101-1",
            LIDER,
            |_| panic!("no debe crear ramas si ya existen"),
            "2026-11-15T10:03:00Z",
        )
        .unwrap();
        assert_eq!(res2[1].asignado_a.as_deref(), Some(LIDER));
        assert_eq!(
            res2[1].rama_asociada.as_deref(),
            Some("/main/dev/T-101-padre-con-hija/T-101-1-subtarea-1")
        );

        // Máquina B sincroniza y llega al mismo estado + notificaciones.
        let sync = e.sincronizar_b();
        assert_eq!(sync.aplicados, 3);
        let t_b = db_tareas::obtener(e.db_b.conexion(), "T-101-1").unwrap();
        assert_eq!(t_b.asignado_a.as_deref(), Some(LIDER));
        assert_eq!(
            notificaciones::de_usuario(e.db_b.conexion(), DEV)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn desasignar_tarea_limpia_responsable_y_rechaza_con_commits() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        crear(
            c,
            &autor_lider,
            &datos_base("Con progreso"),
            "2026-11-15T10:00:00Z",
            HOY,
        )
        .unwrap();

        tomar(
            c,
            &autor_dev,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 3,
                        name: "/main/dev/T-101-con-progreso".into(),
                        head_changeset: 5,
                    },
                )])
            },
            "2026-11-15T10:01:00Z",
        )
        .unwrap();

        // Sin commits: se puede soltar y vuelve a 'por hacer' sin asignado.
        let soltada = desasignar(c, &autor_dev, "T-101", "2026-11-15T10:02:00Z").unwrap();
        assert_eq!(soltada.asignado_a, None);
        assert_eq!(soltada.estado, EstadoTarea::PorHacer);

        // Volver a tomar y registrar un commit: ya no se puede soltar.
        tomar(
            c,
            &autor_dev,
            "T-101",
            |_| Ok(vec![]),
            "2026-11-15T10:03:00Z",
        )
        .unwrap();
        commits::guardar(
            c,
            &commits::Commit {
                id: "c1".into(),
                tarea_id: "T-101".into(),
                hash: "42".into(),
                mensaje: "Avance".into(),
                descripcion: None,
                tipo: Some(TipoTarea::Audio),
                autor: DEV.into(),
                fecha: "2026-11-15T10:04:00Z".into(),
            },
        )
        .unwrap();

        let err = desasignar(c, &autor_dev, "T-101", "2026-11-15T10:05:00Z").unwrap_err();
        assert!(err.to_string().contains("envíos"));

        // "Nadie" en Asignar: un Desarrollador no puede; un Líder la deja sin responsable y la
        // tarea conserva su estado y su rama (tiene check-ins). B recibe lo mismo.
        let mut en_produccion = db_tareas::obtener(c, "T-101").unwrap();
        en_produccion.estado = EstadoTarea::EnProduccion;
        db_tareas::actualizar(c, &en_produccion).unwrap();
        e.sincronizar_b();
        db_tareas::actualizar(e.db_b.conexion(), &en_produccion).unwrap();
        let estado_antes = EstadoTarea::EnProduccion;
        assert!(quitar_responsable(c, &autor_dev, "T-101", "2026-11-15T10:06:00Z").is_err());
        let sin_nadie =
            quitar_responsable(c, &autor_lider, "T-101", "2026-11-15T10:07:00Z").unwrap();
        assert_eq!(sin_nadie.asignado_a, None);
        assert_eq!(sin_nadie.estado, estado_antes);
        assert_eq!(
            sin_nadie.rama_asociada.as_deref(),
            Some("/main/dev/T-101-con-progreso")
        );
        e.sincronizar_b();
        let en_b = db_tareas::obtener(e.db_b.conexion(), "T-101").unwrap();
        assert_eq!((en_b.asignado_a, en_b.estado), (None, estado_antes));
        // Sin responsable ya no hay a quién quitar.
        assert!(quitar_responsable(c, &autor_lider, "T-101", "2026-11-15T10:08:00Z").is_err());
    }

    #[test]
    fn quitar_responsable_sin_check_ins_es_soltarla() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        crear(
            c,
            &lider,
            &datos_base("Sin avance"),
            "2026-11-15T10:00:00Z",
            HOY,
        )
        .unwrap();
        asignar(
            c,
            &lider,
            "T-101",
            DEV,
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 3,
                        name: "/main/dev/T-101-sin-avance".into(),
                        head_changeset: 5,
                    },
                )])
            },
            "2026-11-15T10:01:00Z",
        )
        .unwrap();
        let t = quitar_responsable(c, &lider, "T-101", "2026-11-15T10:02:00Z").unwrap();
        assert_eq!((t.asignado_a, t.estado), (None, EstadoTarea::PorHacer));
    }

    struct EntornoRealPrueba {
        repo_cm: String,
        compartida: PathBuf,
        estado_a: crate::estado::AppState,
        db_b: Db,
        _ws_a_dir: tempfile::TempDir,
        ws_ruta: PathBuf,
        _datos_a: tempfile::TempDir,
        _maquina_b: tempfile::TempDir,
        admin_fila: usuarios::Usuario,
        ramas_creadas: Vec<String>,
    }

    impl EntornoRealPrueba {
        fn nuevo(etiqueta: &str) -> Self {
            use crate::cm::Comando;
            use crate::comandos::acceso::entrar_como_dueno_en;
            use crate::comandos::datos::carpeta_abierta;
            use crate::estado::AppState;

            let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
            let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
            let repo_cm = format!("{repo}@{org}@unity");
            let nube_tmp = tempfile::tempdir().unwrap();
            let nube = nube_tmp.path().to_path_buf();
            let sufijo = chrono::Local::now().format("%H%M%S").to_string();
            let compartida = nube.join(format!("BranchBoard-prueba-{etiqueta}-{sufijo}"));
            std::fs::create_dir_all(&compartida).unwrap();

            let estado_a = AppState::default();
            let ws_a_dir = tempfile::tempdir().unwrap();
            let datos_a = tempfile::tempdir().unwrap();
            let maquina_b = tempfile::tempdir().unwrap();
            let ws_ruta = ws_a_dir.path().to_path_buf();

            Comando::cm()
                .args(["workspace", "create"])
                .arg(format!("bb-prueba-{etiqueta}-{sufijo}"))
                .arg(ws_ruta.to_string_lossy().as_ref())
                .arg(format!("rep:{repo_cm}"))
                .exigir_exito(&estado_a)
                .unwrap();

            if let Err(err) = entrar_como_dueno_en(&estado_a, datos_a.path(), &ws_ruta) {
                let _ = Comando::cm()
                    .args(["workspace", "delete"])
                    .arg(ws_ruta.to_string_lossy().as_ref())
                    .ejecutar(&estado_a);
                let _ = std::fs::remove_dir_all(&compartida);
                panic!("entrar_en falló: {err}");
            }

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

            Self {
                repo_cm,
                compartida,
                estado_a,
                db_b,
                _ws_a_dir: ws_a_dir,
                ws_ruta,
                _datos_a: datos_a,
                _maquina_b: maquina_b,
                admin_fila,
                ramas_creadas: Vec::new(),
            }
        }

        fn registrar_rama(&mut self, rama: impl Into<String>) {
            let rama = rama.into();
            if !self.ramas_creadas.contains(&rama) {
                self.ramas_creadas.push(rama);
            }
        }

        fn registrar_ramas_de(&mut self, tareas: &[Tarea]) {
            for t in tareas {
                if let Some(ref r) = t.rama_asociada {
                    self.registrar_rama(r.clone());
                }
            }
        }

        fn crear_usuario(&self, email: &str, rol: Rol) -> usuarios::Usuario {
            self.estado_a
                .con_db(|db_a| {
                    Ok::<_, crate::error::Error>({
                        let u = crate::identidad::equipo::alta_de_prueba(
                            db_a.conexion(),
                            email,
                            rol,
                            &crate::modelo::hoy_local(),
                        );
                        crate::db::usuarios::insertar(self.db_b.conexion(), &u).unwrap();
                        u
                    })
                })
                .unwrap()
        }

        fn crear_tarea(&self, email: &str, rol: Rol, titulo: &str) -> Tarea {
            let autor = AutorTarea { email, rol };
            self.estado_a
                .con_db(|db_a| {
                    crear(
                        db_a.conexion(),
                        &autor,
                        &DatosNuevaTarea {
                            titulo: titulo.into(),
                            detalles: String::new(),
                            tipo: TipoTarea::Scripting,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                        },
                        &crate::modelo::ahora_iso(),
                        &crate::modelo::hoy_local(),
                    )
                })
                .unwrap()
        }

        fn crear_con_subtareas(
            &self,
            email: &str,
            rol: Rol,
            titulo: &str,
            subs: &[&str],
        ) -> Vec<Tarea> {
            let autor = AutorTarea { email, rol };
            self.estado_a
                .con_db(|db_a| {
                    crear_con_subtareas(
                        db_a.conexion(),
                        &autor,
                        &DatosNuevaTareaConSubtareas {
                            titulo: titulo.into(),
                            detalles: String::new(),
                            tipo: TipoTarea::Scripting,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                            subtareas: subs
                                .iter()
                                .map(|s| DatosSubtareaNueva {
                                    tipo: TipoTarea::UiInterfaz,
                                    titulo: (*s).into(),
                                    detalles: String::new(),
                                })
                                .collect(),
                        },
                        &crate::modelo::ahora_iso(),
                        &crate::modelo::hoy_local(),
                    )
                })
                .unwrap()
        }

        fn commit_real(&self, archivo: &str, contenido: &str, mensaje: &str) {
            use crate::cm::Comando;
            let ruta = self.ws_ruta.join(archivo);
            std::fs::write(&ruta, contenido).unwrap();
            Comando::cm()
                .arg("add")
                .arg(ruta.to_string_lossy().as_ref())
                .en(&self.ws_ruta)
                .exigir_exito(&self.estado_a)
                .unwrap();
            Comando::cm()
                .args(["checkin", "--all", &format!("-c={mensaje}")])
                .en(&self.ws_ruta)
                .exigir_exito(&self.estado_a)
                .unwrap();
        }

        fn volver_a_dev(&self) {
            let _ = crate::ramas::cambiar_a_rama(&self.estado_a, &self.ws_ruta, "/main/dev");
        }

        fn sincronizar_b(&self) -> crate::eventos::lectura::ResumenSincronizacion {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let ahora = Utc::now() + chrono::Duration::minutes(5);
            let sync =
                crate::eventos::servidor_de_prueba::entregar(self.db_b.conexion(), ahora).unwrap();
            assert_eq!(sync.descartados, 0, "no debe descartar eventos válidos");
            sync
        }
    }

    fn correr_entorno_real<F: FnOnce(&mut EntornoRealPrueba)>(etiqueta: &str, f: F) {
        use crate::cm::Comando;

        let mut env = EntornoRealPrueba::nuevo(etiqueta);
        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut env)));

        env.volver_a_dev();
        let ws_str = env.ws_ruta.to_string_lossy().to_string();
        env.estado_a.cerrar_proyecto();
        let _ = Comando::cm()
            .args(["workspace", "delete"])
            .arg(&ws_str)
            .ejecutar(&env.estado_a);

        // Borra ramas en reversa; si alguna quedó por merges cruzados, limpia changesets primero y reintenta.
        let borrar_ramas = |ramas: &[String]| {
            for rama in ramas.iter().rev() {
                let _ = Comando::cm()
                    .args(["branch", "delete", "--delete-changesets"])
                    .arg(format!("br:{rama}@{}", env.repo_cm))
                    .ejecutar(&env.estado_a);
            }
        };
        borrar_ramas(&env.ramas_creadas);
        for _ in 0..2 {
            for rama in &env.ramas_creadas {
                if let Ok(sal) = Comando::cm()
                    .args(["find", "changeset"])
                    .arg(format!(
                        "where branch='{rama}' on repository '{}'",
                        env.repo_cm
                    ))
                    .args(["--format={changesetid}", "--nototal"])
                    .exigir_exito(&env.estado_a)
                {
                    let ids: Vec<&str> = sal
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect();
                    for cs in ids.into_iter().rev() {
                        let _ = Comando::cm()
                            .args(["changeset", "delete", &format!("cs:{cs}@{}", env.repo_cm)])
                            .ejecutar(&env.estado_a);
                    }
                }
            }
        }
        borrar_ramas(&env.ramas_creadas);

        let _ = std::fs::remove_dir_all(&env.compartida);
        drop(env);

        if let Err(err) = resultado {
            std::panic::resume_unwind(err);
        }
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_asignar_y_soltar_tarea() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{asignar_en, cambiar_estado_en, desasignar_en};

        correr_entorno_real("98", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            let admin_email = env.admin_fila.email.clone();

            let grupo =
                env.crear_con_subtareas(&admin_email, Rol::Administrador, "Padre 98", &["Sub 98"]);
            let padre_id = grupo[0].id.clone();
            let sub_id = grupo[1].id.clone();
            let t2 = env.crear_tarea(&admin_email, Rol::Administrador, "Con commit 98");
            let t3 = env.crear_tarea(&admin_email, Rol::Administrador, "Terminada 98");

            // DEV no puede asignar; Admin no puede asignar tarea con subtareas ni terminada.
            env.estado_a.fijar_usuario(Some(DEV));
            assert!(asignar_en(&env.estado_a, &sub_id, DEV).is_err());
            env.estado_a.fijar_usuario(Some(&admin_email));
            assert!(asignar_en(&env.estado_a, &padre_id, DEV).is_err());

            cambiar_estado_en(&env.estado_a, &t3.id, EstadoTarea::EnProduccion).unwrap();
            cambiar_estado_en(&env.estado_a, &t3.id, EstadoTarea::EnRevision).unwrap();
            cambiar_estado_en(&env.estado_a, &t3.id, EstadoTarea::Terminada).unwrap();
            assert!(asignar_en(&env.estado_a, &t3.id, DEV).is_err());

            let ws_inicial = rama_actual_workspace(&env.estado_a, &env.ws_ruta).unwrap();

            // 1) Admin asigna subtarea a DEV: crea ramas en Unity VC sin cambiar el workspace local.
            let res = asignar_en(&env.estado_a, &sub_id, DEV).unwrap();
            assert_eq!(res.len(), 2);
            env.registrar_ramas_de(&res);
            let rama_sub = res[1]
                .rama_asociada
                .clone()
                .expect("subtarea debe tener rama");
            assert_eq!(res[1].asignado_a.as_deref(), Some(DEV));
            let ws_despues = rama_actual_workspace(&env.estado_a, &env.ws_ruta).unwrap();
            assert_eq!(
                ws_despues.rama, ws_inicial.rama,
                "asignar no debe tocar workspace"
            );

            // Máquina B sincroniza asignación y notificación al DEV.
            env.sincronizar_b();
            let sub_b = db_tareas::obtener(env.db_b.conexion(), &sub_id).unwrap();
            assert_eq!(sub_b.asignado_a.as_deref(), Some(DEV));
            assert_eq!(
                notificaciones::de_usuario(env.db_b.conexion(), DEV)
                    .unwrap()
                    .iter()
                    .filter(|n| n.tipo == TipoNotificacion::TareaAsignada)
                    .count(),
                1
            );

            // 2) Reasignar cuando ya tiene rama conserva la rama y cambia el responsable.
            let res2 = asignar_en(&env.estado_a, &sub_id, &admin_email).unwrap();
            let sub2 = res2.iter().find(|t| t.id == sub_id).unwrap();
            assert_eq!(sub2.rama_asociada.as_deref(), Some(rama_sub.as_str()));
            assert_eq!(sub2.asignado_a.as_deref(), Some(admin_email.as_str()));

            // 3) Soltar la subtarea sin check-ins la deja sin responsable y en 'por hacer'.
            let soltada = desasignar_en(&env.estado_a, &sub_id).unwrap();
            assert_eq!(soltada.asignado_a, None);
            assert_eq!(soltada.estado, EstadoTarea::PorHacer);

            // 4) Asignar t2, hacer check-in real y verificar que desasignar rechaza si hay commits.
            let res_t2 = asignar_en(&env.estado_a, &t2.id, &admin_email).unwrap();
            env.registrar_ramas_de(&res_t2);
            let rama_t2 = res_t2[0].rama_asociada.clone().unwrap();
            crate::ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_t2).unwrap();
            env.commit_real("commit-98.txt", "avance 98", "Check-in real 98");
            revisar_actualizaciones_en(&env.estado_a, Some(&t2.id)).unwrap();
            assert!(
                desasignar_en(&env.estado_a, &t2.id).is_err(),
                "desasignar debe rechazar si ya hay check-ins"
            );

            env.volver_a_dev();
            env.sincronizar_b();
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &sub_id)
                    .unwrap()
                    .asignado_a,
                None
            );
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &t2.id)
                    .unwrap()
                    .asignado_a
                    .as_deref(),
                Some(admin_email.as_str())
            );
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_cambiar_estado() {
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{aprobar_tareas_en, cambiar_estado_en, tomar_en};

        correr_entorno_real("99", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            env.crear_usuario(TESTER, Rol::Tester);
            let admin_email = env.admin_fila.email.clone();

            // DEV crea padre + 2 subtareas (quedan pendiente_aprobacion = true).
            let grupo = env.crear_con_subtareas(
                DEV,
                Rol::Desarrollador,
                "Padre 99",
                &["Sub 99 A", "Sub 99 B"],
            );
            let padre_id = grupo[0].id.clone();
            let sub1_id = grupo[1].id.clone();
            let sub2_id = grupo[2].id.clone();
            let origen = env.crear_tarea(&admin_email, Rol::Administrador, "Origen prestamo 99");

            // Pendiente de aprobación rechaza pasar a EnRevision.
            assert!(cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::EnRevision).is_err());

            // Admin aprueba las 3 y toma sub1 y sub2 en Unity VC.
            aprobar_tareas_en(
                &env.estado_a,
                &[padre_id.clone(), sub1_id.clone(), sub2_id.clone()],
            )
            .unwrap();
            let t1 = tomar_en(&env.estado_a, &sub1_id).unwrap();
            env.registrar_ramas_de(&t1);
            let t2 = tomar_en(&env.estado_a, &sub2_id).unwrap();
            env.registrar_ramas_de(&t2);

            // Check-in real en sub2 para comprobar bloqueo de regreso a PorHacer.
            env.commit_real("commit-99.txt", "codigo 99", "Commit real 99");
            revisar_actualizaciones_en(&env.estado_a, Some(&sub2_id)).unwrap();
            env.volver_a_dev();

            // Pasar ambas subtareas a EnProduccion recalcula automáticamente al padre a EnProduccion.
            cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::EnProduccion).unwrap();
            cambiar_estado_en(&env.estado_a, &sub2_id, EstadoTarea::EnProduccion).unwrap();
            assert_eq!(
                env.estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &padre_id))
                    .unwrap()
                    .estado,
                EstadoTarea::EnProduccion
            );
            assert!(cambiar_estado_en(&env.estado_a, &padre_id, EstadoTarea::EnRevision).is_err());

            // sub1 -> EnRevision genera notificación TareaARevision.
            cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::EnRevision).unwrap();

            // Préstamo vigente sobre sub2 avisa al mandarla a EnRevision.
            env.estado_a
                .con_db(|db| {
                    commits::insertar_prestamo(
                        db.conexion(),
                        &commits::CambioPrestado {
                            id: "P-99".into(),
                            tarea_id: sub2_id.clone(),
                            origen_id: origen.id.clone(),
                            hash: None,
                            autor: admin_email.clone(),
                            fecha: crate::modelo::hoy_local(),
                            archivos: vec!["Assets/P99.cs".into()],
                            archivos_tocados: vec![],
                            quitado_en: None,
                            quitado_por: None,
                            changeset_merge: None,
                            changeset_limpio: None,
                        },
                    )
                })
                .unwrap();
            let rev2 = cambiar_estado_en(&env.estado_a, &sub2_id, EstadoTarea::EnRevision).unwrap();
            assert!(!rev2.aviso_prestamos.is_empty());

            // Desarrollador y Tester no pueden mandar a Terminada.
            env.estado_a.fijar_usuario(Some(DEV));
            assert!(cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::Terminada).is_err());
            env.estado_a.fijar_usuario(Some(TESTER));
            assert!(cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::Terminada).is_err());

            // Admin termina sub1; sub2 con préstamo vigente bloquea Terminada hasta quitar el préstamo.
            env.estado_a.fijar_usuario(Some(&admin_email));
            cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::Terminada).unwrap();
            assert!(cambiar_estado_en(&env.estado_a, &sub2_id, EstadoTarea::Terminada).is_err());
            env.estado_a
                .con_db(|db| {
                    commits::quitar_prestamo(
                        db.conexion(),
                        "P-99",
                        &admin_email,
                        &crate::modelo::hoy_local(),
                    )
                })
                .unwrap();
            cambiar_estado_en(&env.estado_a, &sub2_id, EstadoTarea::Terminada).unwrap();
            assert_eq!(
                env.estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &padre_id))
                    .unwrap()
                    .estado,
                EstadoTarea::EnRevision
            );
            cambiar_estado_en(&env.estado_a, &padre_id, EstadoTarea::Terminada).unwrap();
            let padre_term = env
                .estado_a
                .con_db(|db| db_tareas::obtener(db.conexion(), &padre_id))
                .unwrap();
            assert_eq!(padre_term.estado, EstadoTarea::Terminada);
            assert!(padre_term.fecha_completada.is_some());

            // Hacia atrás: sub2 con commit impide devolver el subárbol a PorHacer, pero sí a EnProduccion.
            assert!(cambiar_estado_en(&env.estado_a, &padre_id, EstadoTarea::PorHacer).is_err());
            cambiar_estado_en(&env.estado_a, &padre_id, EstadoTarea::EnProduccion).unwrap();
            assert_eq!(
                env.estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &sub2_id))
                    .unwrap()
                    .estado,
                EstadoTarea::EnProduccion
            );
            // sub1 (sin commits) vuelve a PorHacer; sub2 (con commit) lo rechaza.
            cambiar_estado_en(&env.estado_a, &sub1_id, EstadoTarea::PorHacer).unwrap();
            assert!(cambiar_estado_en(&env.estado_a, &sub2_id, EstadoTarea::PorHacer).is_err());

            // Máquina B sincroniza vía OneDrive el estado final del subárbol y las notificaciones.
            env.sincronizar_b();
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &padre_id)
                    .unwrap()
                    .estado,
                EstadoTarea::EnProduccion
            );
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &sub1_id)
                    .unwrap()
                    .estado,
                EstadoTarea::PorHacer
            );
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &sub2_id)
                    .unwrap()
                    .estado,
                EstadoTarea::EnProduccion
            );
            assert!(
                notificaciones::de_usuario(env.db_b.conexion(), &admin_email)
                    .unwrap()
                    .iter()
                    .any(|n| n.tipo == TipoNotificacion::TareaARevision)
            );
        });
    }

    #[test]
    fn cambiar_estado_calcula_padres_subarbol_commits_prestamos_y_roles() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        // 1. Tarea pendiente de aprobación no puede ir a revisión.
        crear(
            c,
            &autor_dev,
            &datos_base("Pendiente"),
            "2026-11-15T10:00:00Z",
            HOY,
        )
        .unwrap();
        let err = cambiar_estado(
            c,
            &autor_dev,
            "T-101",
            EstadoTarea::EnRevision,
            "2026-11-15T10:01:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("pendiente de aprobación"));

        // 2. Tarea padre con dos subtareas: calcular estado de abajo hacia arriba.
        crear_con_subtareas(
            c,
            &autor_lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Sistema de UI".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![
                    DatosSubtareaNueva {
                        tipo: TipoTarea::UiInterfaz,
                        titulo: "Botones".into(),
                        detalles: String::new(),
                    },
                    DatosSubtareaNueva {
                        tipo: TipoTarea::Audio,
                        titulo: "Click".into(),
                        detalles: String::new(),
                    },
                ],
            },
            "2026-11-15T10:02:00Z",
            HOY,
        )
        .unwrap();

        // Al pasar una hija a EnProduccion, el padre pasa a EnProduccion y hereda responsable.
        let r1 = cambiar_estado(
            c,
            &autor_dev,
            "T-102-1",
            EstadoTarea::EnProduccion,
            "2026-11-15T10:03:00Z",
        )
        .unwrap();
        let padre = r1.tareas.iter().find(|t| t.id == "T-102").unwrap();
        assert_eq!(padre.estado, EstadoTarea::EnProduccion);
        assert_eq!(padre.asignado_a.as_deref(), Some(DEV));

        // Padre no puede ir a EnRevision si T-102-2 sigue abierta.
        let err = cambiar_estado(
            c,
            &autor_lider,
            "T-102",
            EstadoTarea::EnRevision,
            "2026-11-15T10:04:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("subtareas abiertas"));

        // Pasar ambas hijas a EnRevision (con préstamo en T-102-2 -> avisa préstamo y notifica).
        commits::insertar_prestamo(
            c,
            &commits::CambioPrestado {
                id: "p1".into(),
                tarea_id: "T-102-2".into(),
                origen_id: "T-101".into(),
                hash: None,
                autor: DEV.into(),
                fecha: HOY.into(),
                archivos: vec!["Assets/a.cs".into()],
                archivos_tocados: vec![],
                quitado_en: None,
                quitado_por: None,
                changeset_merge: None,
                changeset_limpio: None,
            },
        )
        .unwrap();

        cambiar_estado(
            c,
            &autor_dev,
            "T-102-1",
            EstadoTarea::EnRevision,
            "2026-11-15T10:05:00Z",
        )
        .unwrap();
        let r2 = cambiar_estado(
            c,
            &autor_dev,
            "T-102-2",
            EstadoTarea::EnRevision,
            "2026-11-15T10:06:00Z",
        )
        .unwrap();
        assert_eq!(r2.aviso_prestamos, vec!["T-101".to_string()]);
        let padre = r2.tareas.iter().find(|t| t.id == "T-102").unwrap();
        assert_eq!(padre.estado, EstadoTarea::EnRevision);
        assert!(!notificaciones::de_usuario(c, LIDER).unwrap().is_empty());

        // Desarrollador no puede mandar a Terminada.
        let err = cambiar_estado(
            c,
            &autor_dev,
            "T-102-1",
            EstadoTarea::Terminada,
            "2026-11-15T10:07:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("Líder o Administrador"));

        // No puede terminar T-102-2 mientras tenga préstamo vigente; al quitarlo sí puede.
        let err = cambiar_estado(
            c,
            &autor_lider,
            "T-102-2",
            EstadoTarea::Terminada,
            "2026-11-15T10:08:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("cambios prestados"));
        commits::quitar_prestamo(c, "p1", LIDER, HOY).unwrap();

        // Mover hacia atrás (EnProduccion) baja todo el subárbol; con commits no vuelve a PorHacer.
        let r3 = cambiar_estado(
            c,
            &autor_lider,
            "T-102",
            EstadoTarea::EnProduccion,
            "2026-11-15T10:09:00Z",
        )
        .unwrap();
        assert!(r3
            .tareas
            .iter()
            .filter(|t| t.id.starts_with("T-102"))
            .all(|t| t.estado == EstadoTarea::EnProduccion));

        commits::guardar(
            c,
            &commits::Commit {
                id: "c99".into(),
                tarea_id: "T-102-1".into(),
                hash: "77".into(),
                mensaje: "Trabajo".into(),
                descripcion: None,
                tipo: Some(TipoTarea::UiInterfaz),
                autor: DEV.into(),
                fecha: "2026-11-15T10:10:00Z".into(),
            },
        )
        .unwrap();
        let err = cambiar_estado(
            c,
            &autor_lider,
            "T-102",
            EstadoTarea::PorHacer,
            "2026-11-15T10:11:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("envíos"));

        // Máquina B sincroniza y llega al mismo estado.
        let sync = e.sincronizar_b();
        assert!(sync.aplicados >= 6);
        assert_eq!(sync.descartados, 0);
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-102")
                .unwrap()
                .estado,
            EstadoTarea::EnProduccion
        );
    }

    #[test]
    fn borrar_progreso_y_reabrir_cumplen_reglas_y_notifican() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_admin = AutorTarea {
            email: ADMIN,
            rol: Rol::Administrador,
        };
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        crear(
            c,
            &autor_lider,
            &datos_base("Tarea para borrar progreso y reabrir"),
            "2026-11-15T10:00:00Z",
            HOY,
        )
        .unwrap();
        tomar(
            c,
            &autor_dev,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 1,
                        name: "/main/dev/T-101-tarea-para-borrar".into(),
                        head_changeset: 5,
                    },
                )])
            },
            "2026-11-15T10:01:00Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &autor_dev,
            "T-101",
            EstadoTarea::EnProduccion,
            "2026-11-15T10:02:00Z",
        )
        .unwrap();
        commits::guardar(
            c,
            &commits::Commit {
                id: "c1".into(),
                tarea_id: "T-101".into(),
                hash: "10".into(),
                mensaje: "Avance".into(),
                descripcion: None,
                tipo: Some(TipoTarea::Scripting),
                autor: DEV.into(),
                fecha: "2026-11-15T10:03:00Z".into(),
            },
        )
        .unwrap();
        commits::insertar_prestamo(
            c,
            &commits::CambioPrestado {
                id: "p1".into(),
                tarea_id: "T-101".into(),
                origen_id: "T-100".into(),
                hash: None,
                autor: DEV.into(),
                fecha: HOY.into(),
                archivos: vec![],
                archivos_tocados: vec![],
                quitado_en: None,
                quitado_por: None,
                changeset_merge: None,
                changeset_limpio: None,
            },
        )
        .unwrap();

        let lista = borrar_progreso(c, &autor_dev, "T-101", "2026-11-15T10:04:00Z").unwrap();
        let t = lista.iter().find(|x| x.id == "T-101").unwrap();
        assert_eq!(t.estado, EstadoTarea::PorHacer);
        assert_eq!(t.asignado_a.as_deref(), Some(DEV));
        assert!(t.rama_asociada.is_some());
        assert!(commits::de_tarea(c, "T-101").unwrap().is_empty());
        assert!(commits::prestamos_de_tarea(c, "T-101").unwrap().is_empty());

        // Motivo vacío o tarea no terminada rechaza reabrir.
        let err = reabrir(c, &autor_lider, "T-101", "   ", "2026-11-15T10:05:00Z").unwrap_err();
        assert!(err.to_string().contains("motivo"));
        let err = reabrir(
            c,
            &autor_lider,
            "T-101",
            "Falta prueba",
            "2026-11-15T10:05:00Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("terminadas"));

        // Pasar a terminada y reabrir 3 veces con Líder; la 4ª solo Administrador.
        for n in 1..=3u32 {
            let m_fin = n * 2;
            let m_re = n * 2 + 1;
            cambiar_estado(
                c,
                &autor_lider,
                "T-101",
                EstadoTarea::Terminada,
                &format!("2026-11-15T10:1{m_fin}:00Z"),
            )
            .unwrap();
            let r = reabrir(
                c,
                &autor_lider,
                "T-101",
                &format!("Motivo {n}"),
                &format!("2026-11-15T10:1{m_re}:00Z"),
            )
            .unwrap();
            assert_eq!(r.estado, EstadoTarea::EnRevision);
            assert_eq!(r.reaperturas, n);
            assert_eq!(r.fecha_completada, None);
        }

        // Su rama sigue unida a dev: la detección no la vuelve a cerrar.
        let t = cerrar_por_deteccion(c, &autor_dev, "T-101", "2026-11-15T10:20:00Z", HOY).unwrap();
        assert_eq!(t.estado, EstadoTarea::EnRevision);

        cambiar_estado(
            c,
            &autor_lider,
            "T-101",
            EstadoTarea::Terminada,
            "2026-11-15T10:30:00Z",
        )
        .unwrap();
        // Terminada: se rechaza antes de tocar su rama en Unity VC.
        assert!(ramas_por_revertir(c, "T-101").is_err());
        let err =
            reabrir(c, &autor_lider, "T-101", "Motivo 4", "2026-11-15T10:31:00Z").unwrap_err();
        assert!(err.to_string().contains("Administrador"));

        let r4 = reabrir(
            c,
            &autor_admin,
            "T-101",
            "Motivo 4 admin",
            "2026-11-15T10:32:00Z",
        )
        .unwrap();
        assert_eq!(r4.reaperturas, 4);
        assert_eq!(r4.estado, EstadoTarea::EnRevision);
        assert!(notificaciones::de_usuario(c, LIDER)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::TareaReabierta));

        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        let t_b = db_tareas::obtener(e.db_b.conexion(), "T-101").unwrap();
        assert_eq!(t_b.reaperturas, 4);
        assert_eq!(t_b.estado, EstadoTarea::EnRevision);
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_borrar_progreso() {
        use crate::cm::Comando;
        use crate::comandos::tareas::{
            borrar_progreso_en, cambiar_estado_en, reabrir_en, tomar_en,
        };

        correr_entorno_real("100", |env| {
            env.crear_usuario(LIDER, Rol::Lider);
            let admin_email = env.admin_fila.email.clone();

            let t1 = env.crear_tarea(&admin_email, Rol::Administrador, "Borrar progreso 100");
            let t2 = env.crear_tarea(&admin_email, Rol::Administrador, "Reabrir 100");
            let t3 = env.crear_tarea(&admin_email, Rol::Administrador, "Subtractive origen 100");
            let t4 = env.crear_tarea(&admin_email, Rol::Administrador, "Subtractive destino 100");

            // 1) T-101: check-in real + cambio sin check-in + préstamo en SQLite -> borrar_progreso revierte todo.
            let tomadas1 = tomar_en(&env.estado_a, &t1.id).unwrap();
            env.registrar_ramas_de(&tomadas1);
            let rama1 = tomadas1[0].rama_asociada.clone().unwrap();
            env.commit_real("avance-100.txt", "hola", "Avance real 100");
            std::fs::write(env.ws_ruta.join("pendiente-100.txt"), "pendiente").unwrap();
            Comando::cm()
                .arg("add")
                .arg(
                    env.ws_ruta
                        .join("pendiente-100.txt")
                        .to_string_lossy()
                        .as_ref(),
                )
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            env.estado_a
                .con_db(|db| {
                    commits::insertar_prestamo(
                        db.conexion(),
                        &commits::CambioPrestado {
                            id: "P-100".into(),
                            tarea_id: t1.id.clone(),
                            origen_id: t2.id.clone(),
                            hash: None,
                            autor: admin_email.clone(),
                            fecha: crate::modelo::hoy_local(),
                            archivos: vec!["Assets/P100.cs".into()],
                            archivos_tocados: vec![],
                            quitado_en: None,
                            quitado_por: None,
                            changeset_merge: None,
                            changeset_limpio: None,
                        },
                    )
                })
                .unwrap();

            let lista = borrar_progreso_en(&env.estado_a, &t1.id).unwrap();
            let res_t1 = lista.iter().find(|x| x.id == t1.id).unwrap();
            assert_eq!(res_t1.estado, EstadoTarea::PorHacer);
            assert!(res_t1.rama_asociada.is_some());
            assert!(
                crate::ramas::cambios_pendientes(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .is_empty()
            );
            let cs_restantes = Comando::cm()
                .args(["find", "changeset"])
                .arg(format!(
                    "where branch='{rama1}' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={changesetid}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap();
            assert!(
                cs_restantes.trim().is_empty(),
                "no deben quedar changesets tras revertir: {cs_restantes}"
            );

            // 2) T-103 + T-104: cuando hay préstamo/cherrypick hacia otra rama, usa `cm merge --subtractive`.
            let tomadas3 = tomar_en(&env.estado_a, &t3.id).unwrap();
            env.registrar_ramas_de(&tomadas3);
            let rama3 = tomadas3[0].rama_asociada.clone().unwrap();
            env.commit_real(
                "subtractive-100.txt",
                "codigo prestado",
                "Commit prestable 100",
            );
            let cs3 = Comando::cm()
                .args(["find", "changeset"])
                .arg(format!(
                    "where branch='{rama3}' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={changesetid}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap()
                .lines()
                .last()
                .unwrap()
                .trim()
                .to_string();
            let tomadas4 = tomar_en(&env.estado_a, &t4.id).unwrap();
            env.registrar_ramas_de(&tomadas4);
            Comando::cm()
                .args(["merge", &format!("cs:{cs3}"), "--cherrypicking", "--merge"])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            Comando::cm()
                .args(["checkin", "--all", "-c=Cherrypick prestamo 100"])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            borrar_progreso_en(&env.estado_a, &t3.id).unwrap();
            assert!(!env.ws_ruta.join("subtractive-100.txt").exists());
            env.volver_a_dev();

            // 3) Reabrir tarea terminada hasta 3 veces como Líder; 4ta rechaza para Líder y acepta para Admin.
            let tomadas2 = tomar_en(&env.estado_a, &t2.id).unwrap();
            env.registrar_ramas_de(&tomadas2);
            env.volver_a_dev();
            cambiar_estado_en(&env.estado_a, &t2.id, EstadoTarea::EnProduccion).unwrap();
            for intento in 1..=3 {
                env.estado_a.fijar_usuario(Some(&admin_email));
                if intento == 1 {
                    cambiar_estado_en(&env.estado_a, &t2.id, EstadoTarea::EnRevision).unwrap();
                }
                cambiar_estado_en(&env.estado_a, &t2.id, EstadoTarea::Terminada).unwrap();
                env.estado_a.fijar_usuario(Some(LIDER));
                let reabierta =
                    reabrir_en(&env.estado_a, &t2.id, &format!("Reapertura {intento}")).unwrap();
                assert_eq!(reabierta.estado, EstadoTarea::EnRevision);
                assert_eq!(reabierta.reaperturas, intento);
            }
            env.estado_a.fijar_usuario(Some(&admin_email));
            cambiar_estado_en(&env.estado_a, &t2.id, EstadoTarea::Terminada).unwrap();
            env.estado_a.fijar_usuario(Some(LIDER));
            assert!(reabrir_en(&env.estado_a, &t2.id, "Cuarta por lider").is_err());

            env.estado_a.fijar_usuario(Some(&admin_email));
            let cuarta = reabrir_en(&env.estado_a, &t2.id, "Cuarta por admin").unwrap();
            assert_eq!(cuarta.reaperturas, 4);
            assert_eq!(cuarta.estado, EstadoTarea::EnRevision);

            // 4) Máquina B sincroniza vía OneDrive el borrado de progreso, las reaperturas y notificaciones.
            env.sincronizar_b();
            let t1_b = db_tareas::obtener(env.db_b.conexion(), &t1.id).unwrap();
            assert_eq!(t1_b.estado, EstadoTarea::PorHacer);
            assert!(commits::de_tarea(env.db_b.conexion(), &t1.id)
                .unwrap()
                .is_empty());
            assert!(commits::prestamos_de_tarea(env.db_b.conexion(), &t1.id)
                .unwrap()
                .is_empty());
            let t2_b = db_tareas::obtener(env.db_b.conexion(), &t2.id).unwrap();
            assert_eq!(t2_b.estado, EstadoTarea::EnRevision);
            assert_eq!(t2_b.reaperturas, 4);
            assert!(notificaciones::de_usuario(env.db_b.conexion(), LIDER)
                .unwrap()
                .iter()
                .any(|n| n.tipo == TipoNotificacion::TareaReabierta));
        });
    }

    #[test]
    fn aprobar_editar_y_advertir_tareas_pendientes() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        for (i, titulo) in ["Pendiente 1", "Pendiente 2", "Pendiente 3"]
            .into_iter()
            .enumerate()
        {
            crear(
                c,
                &autor_dev,
                &datos_base(titulo),
                &format!("2026-11-15T10:0{i}:00Z"),
                HOY,
            )
            .unwrap();
        }

        // Desarrollador no puede aprobar, editar_y_aprobar ni advertir.
        assert!(matches!(
            aprobar_tarea(c, &autor_dev, "T-101", "2026-11-15T10:05:00Z").unwrap_err(),
            Error::SinPermiso
        ));
        assert!(matches!(
            advertir_pendiente(c, &autor_dev, "T-101", "Falta info", "2026-11-15T10:05:00Z")
                .unwrap_err(),
            Error::SinPermiso
        ));

        // Advertir deja pendiente_aprobacion = true y crea notificación #12 al creador.
        advertir_pendiente(
            c,
            &autor_lider,
            "T-101",
            "Detalla mejor la meta",
            "2026-11-15T10:06:00Z",
        )
        .unwrap();
        assert!(db_tareas::obtener(c, "T-101").unwrap().pendiente_aprobacion);
        assert!(notificaciones::de_usuario(c, DEV)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::Advertencia));

        // Editar y aprobar cambia campos y aprueba en un solo evento + notificación #11.
        let editada = editar_y_aprobar(
            c,
            &autor_lider,
            "T-101",
            &CambiosTarea {
                titulo: Some("Pendiente 1 corregida".into()),
                ..Default::default()
            },
            "2026-11-15T10:07:00Z",
        )
        .unwrap();
        assert_eq!(editada.titulo, "Pendiente 1 corregida");
        assert!(!editada.pendiente_aprobacion);
        assert!(notificaciones::de_usuario(c, DEV)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::EditadaAprobada));

        // aprobar_tareas aprueba T-102 y T-103 en una operación sin tocar estado.
        let lista = aprobar_tareas(
            c,
            &autor_lider,
            &["T-102".into(), "T-103".into()],
            "2026-11-15T10:08:00Z",
        )
        .unwrap();
        assert!(lista.iter().all(|t| !t.pendiente_aprobacion));

        // Máquina B sincroniza y llega al mismo estado y notificaciones.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        assert!(
            !db_tareas::obtener(e.db_b.conexion(), "T-101")
                .unwrap()
                .pendiente_aprobacion
        );
        assert!(
            !db_tareas::obtener(e.db_b.conexion(), "T-103")
                .unwrap()
                .pendiente_aprobacion
        );
        assert_eq!(
            notificaciones::de_usuario(e.db_b.conexion(), DEV)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_aprobar_editar_y_advertir() {
        use crate::comandos::tareas::{
            advertir_pendiente_en, aprobar_tarea_en, aprobar_tareas_en, editar_y_aprobar_en,
        };

        correr_entorno_real("101", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            env.crear_usuario(LIDER, Rol::Lider);

            // DEV crea 4 tareas pendientes de aprobación.
            let t1 = env.crear_tarea(DEV, Rol::Desarrollador, "Pendiente 101 A");
            let t2 = env.crear_tarea(DEV, Rol::Desarrollador, "Pendiente 101 B");
            let t3 = env.crear_tarea(DEV, Rol::Desarrollador, "Pendiente 101 C");
            let t4 = env.crear_tarea(DEV, Rol::Desarrollador, "Pendiente 101 D");
            assert!(t1.pendiente_aprobacion && t2.pendiente_aprobacion);

            // DEV no puede aprobar, editar ni advertir.
            env.estado_a.fijar_usuario(Some(DEV));
            assert!(aprobar_tarea_en(&env.estado_a, &t2.id).is_err());
            assert!(aprobar_tareas_en(&env.estado_a, &[t3.id.clone(), t4.id.clone()]).is_err());
            assert!(advertir_pendiente_en(&env.estado_a, &t1.id, "No autorizado").is_err());

            // Líder advierte T1 (sigue pendiente), luego edita+aprueba T1, aprueba T2 y aprueba T3+T4 en lote.
            env.estado_a.fijar_usuario(Some(LIDER));
            advertir_pendiente_en(&env.estado_a, &t1.id, "Detalla mejor la meta").unwrap();
            assert!(
                env.estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &t1.id))
                    .unwrap()
                    .pendiente_aprobacion
            );

            let editada = editar_y_aprobar_en(
                &env.estado_a,
                &t1.id,
                &CambiosTarea {
                    titulo: Some("Pendiente 101 A corregida".into()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(editada.titulo, "Pendiente 101 A corregida");
            assert!(!editada.pendiente_aprobacion);

            let aprobada2 = aprobar_tarea_en(&env.estado_a, &t2.id).unwrap();
            assert!(!aprobada2.pendiente_aprobacion);

            let lote = aprobar_tareas_en(&env.estado_a, &[t3.id.clone(), t4.id.clone()]).unwrap();
            assert_eq!(lote.len(), 4);
            assert!(lote.iter().all(|t| !t.pendiente_aprobacion));

            // Máquina B sincroniza vía OneDrive: todas aprobadas y el creador DEV recibe las dos notificaciones.
            env.sincronizar_b();
            let t1_b = db_tareas::obtener(env.db_b.conexion(), &t1.id).unwrap();
            assert_eq!(t1_b.titulo, "Pendiente 101 A corregida");
            for tid in [&t1.id, &t2.id, &t3.id, &t4.id] {
                assert!(
                    !db_tareas::obtener(env.db_b.conexion(), tid)
                        .unwrap()
                        .pendiente_aprobacion
                );
            }
            let notis_dev = notificaciones::de_usuario(env.db_b.conexion(), DEV).unwrap();
            assert!(notis_dev
                .iter()
                .any(|n| n.tipo == TipoNotificacion::Advertencia));
            assert!(notis_dev
                .iter()
                .any(|n| n.tipo == TipoNotificacion::EditadaAprobada));
        });
    }

    #[test]
    fn creador_elimina_sus_tareas_y_retira_aprobaciones_en_dos_bases() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        for (email, rol) in [
            (DEV, Rol::Desarrollador),
            (TESTER, Rol::Tester),
            (COLAB, Rol::ColaboradorExterno),
        ] {
            let autor = AutorTarea { email, rol };
            let tarea = crear(c, &autor, &datos_base("Propia pendiente"), AHORA, HOY).unwrap();
            assert!(tarea.pendiente_aprobacion);
            proponer_edicion(
                c,
                &autor,
                &tarea.id,
                "Propia editada",
                "Detalles",
                None,
                "2026-11-15T15:01:00Z",
                HOY,
            )
            .unwrap();
            assert!(ediciones::de_tarea(c, &tarea.id).unwrap().is_some());
            let ajeno = AutorTarea {
                email: LIDER,
                rol: Rol::Desarrollador,
            };
            assert!(matches!(
                eliminar(c, &ajeno, &tarea.id, "", AHORA),
                Err(Error::SinPermiso)
            ));
            assert!(!db_tareas::obtener(c, &tarea.id).unwrap().eliminada);
            // El autor real viene de la sesión/evento, nunca de un campo del payload.
            let forjado = Evento::nuevo(
                "eliminar_tarea_propia",
                Some(&tarea.id),
                LIDER,
                serde_json::json!({ "id": tarea.id, "justificacion": "" }),
            );
            assert!(matches!(
                aplicar_evento(c, &forjado),
                Err(Error::SinPermiso)
            ));
            let afectadas = eliminar(c, &autor, &tarea.id, "", "2026-11-15T15:02:00Z").unwrap();
            assert_eq!(afectadas.len(), 1);
            assert!(afectadas[0].eliminada);
            assert!(!afectadas[0].pendiente_aprobacion);
            assert!(ediciones::de_tarea(c, &tarea.id).unwrap().is_none());
            assert_eq!(e.sincronizar_b().descartados, 0);
            let b = db_tareas::obtener(e.db_b.conexion(), &tarea.id).unwrap();
            assert!(b.eliminada && !b.pendiente_aprobacion);
            assert!(ediciones::de_tarea(e.db_b.conexion(), &tarea.id)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn lider_y_admin_eliminan_tareas_ajenas_en_revision_sin_justificacion() {
        for (email, rol) in [(LIDER, Rol::Lider), (ADMIN, Rol::Administrador)] {
            let e = Escenario::nuevo();
            let c = e.db_a.conexion();
            let creador = AutorTarea {
                email: DEV,
                rol: Rol::Desarrollador,
            };
            let tarea = crear(c, &creador, &datos_base("Ajena en revisión"), AHORA, HOY).unwrap();
            let mut revision = tarea.clone();
            revision.estado = EstadoTarea::EnRevision;
            db_tareas::actualizar(c, &revision).unwrap();
            let gestor = AutorTarea { email, rol };
            assert!(eliminar(c, &gestor, &tarea.id, "", AHORA).unwrap()[0].eliminada);
            assert!(listar(c)
                .unwrap()
                .iter()
                .all(|t| t.id != tarea.id || t.eliminada));
            assert_eq!(listar_papelera(c).unwrap()[0].id, tarea.id);
        }
    }

    #[test]
    fn vaciar_papelera_borra_lo_propio_y_el_lider_todo() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let nueva = |id: &str, creador: &str, padre: Option<&str>| {
            let mut t = db_tareas::Tarea::nueva(id, id, TipoTarea::Scripting, creador, HOY);
            t.tarea_padre_id = padre.map(str::to_string);
            t.eliminada = true;
            for db in [&e.db_a, &e.db_b] {
                db_tareas::insertar(db.conexion(), &t).unwrap();
            }
        };
        nueva("T-201", DEV, None);
        nueva("T-201-1", DEV, Some("T-201"));
        // General propia con una subtarea ajena: no se puede llevar la de otra persona.
        nueva("T-202", DEV, None);
        nueva("T-202-1", LIDER, Some("T-202"));
        // Subtarea propia bajo una ajena: se va sola.
        nueva("T-203", LIDER, None);
        nueva("T-203-1", DEV, Some("T-203"));

        assert!(matches!(
            eliminar_definitivamente(c, &dev, "T-203", "2026-11-15T15:00:00Z"),
            Err(Error::SinPermiso)
        ));
        let mut ids: Vec<String> = vaciar_papelera(c, &dev, "2026-11-15T15:00:01Z")
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        ids.sort();
        assert_eq!(ids, ["T-201", "T-201-1", "T-203-1"]);

        // Un evento forjado no borra lo ajeno.
        let forjado = Evento::nuevo(
            "eliminar_definitivamente_propia",
            Some("T-203"),
            DEV,
            serde_json::json!({ "id": "T-203", "conservar_estado": false }),
        );
        assert!(matches!(
            aplicar_evento(c, &forjado),
            Err(Error::SinPermiso)
        ));

        assert_eq!(e.sincronizar_b().descartados, 0);
        assert_eq!(listar_papelera(e.db_b.conexion()).unwrap().len(), 3);
        assert_eq!(
            vaciar_papelera(c, &lider, "2026-11-15T15:00:02Z")
                .unwrap()
                .len(),
            3
        );
        assert!(listar_papelera(c).unwrap().is_empty());
        assert_eq!(e.sincronizar_b().descartados, 0);
        assert!(listar_papelera(e.db_b.conexion()).unwrap().is_empty());
    }

    #[test]
    fn avisa_la_revision_a_quien_lleva_la_general_y_la_aprobacion_al_responsable() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let mut general = db_tareas::Tarea::nueva("T-301", "G", TipoTarea::Scripting, LIDER, HOY);
        general.asignado_a = Some(TESTER.into());
        general.estado = EstadoTarea::EnProduccion;
        db_tareas::insertar(c, &general).unwrap();
        let mut sub = db_tareas::Tarea::nueva("T-301-1", "S", TipoTarea::Scripting, LIDER, HOY);
        sub.tarea_padre_id = Some("T-301".into());
        sub.asignado_a = Some(DEV.into());
        sub.estado = EstadoTarea::EnProduccion;
        db_tareas::insertar(c, &sub).unwrap();
        let cuantas = |correo: &str, tipo: TipoNotificacion| {
            notificaciones::de_usuario(c, correo)
                .unwrap()
                .iter()
                .filter(|n| n.tipo == tipo && n.tarea_id.as_deref() == Some("T-301-1"))
                .count()
        };
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        cambiar_estado(
            c,
            &dev,
            "T-301-1",
            EstadoTarea::EnRevision,
            "2026-11-15T15:00:00Z",
        )
        .unwrap();
        assert_eq!(cuantas(TESTER, TipoNotificacion::TareaARevision), 1);
        assert_eq!(cuantas(LIDER, TipoNotificacion::TareaARevision), 1);
        assert_eq!(cuantas(DEV, TipoNotificacion::TareaARevision), 0);

        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        registrar_merge_autorizado(
            c,
            &lider,
            "T-301-1",
            "/main/dev",
            Some(7),
            "2026-11-15T15:01:00Z",
        )
        .unwrap();
        assert_eq!(cuantas(DEV, TipoNotificacion::EditadaAprobada), 1);
        assert_eq!(cuantas(LIDER, TipoNotificacion::EditadaAprobada), 0);
    }

    #[test]
    fn eliminar_y_papelera_con_cascada_notificaciones_y_purga() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };

        // Padre T-101 creado por DEV, con dos subtareas:
        // T-101-1 (activa) y T-101-2 (terminada). Además T-102 independiente.
        crear(c, &autor_dev, &datos_base("Padre"), AHORA, HOY).unwrap();

        let mut sub_activa = datos_base("Sub activa");
        sub_activa.tarea_padre_id = Some("T-101".into());
        crear(c, &autor_dev, &sub_activa, "2026-11-15T15:00:01Z", HOY).unwrap();

        let mut sub_term = datos_base("Sub terminada");
        sub_term.tarea_padre_id = Some("T-101".into());
        crear(c, &autor_lider, &sub_term, "2026-11-15T15:00:02Z", HOY).unwrap();
        cambiar_estado(
            c,
            &autor_lider,
            "T-101-2",
            EstadoTarea::EnProduccion,
            "2026-11-15T15:00:03Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &autor_lider,
            "T-101-2",
            EstadoTarea::Terminada,
            "2026-11-15T15:00:04Z",
        )
        .unwrap();

        crear(
            c,
            &autor_dev,
            &datos_base("Otra tarea"),
            "2026-11-15T15:00:05Z",
            HOY,
        )
        .unwrap();

        // Ni el creador puede arrastrar subtareas de otra persona; sin rol se rechaza.
        let mut ajena = db_tareas::obtener(c, "T-101-1").unwrap();
        ajena.creado_por = LIDER.into();
        db_tareas::actualizar(c, &ajena).unwrap();
        assert!(matches!(
            eliminar(c, &autor_dev, "T-101", "Motivo", "2026-11-15T15:00:06Z").unwrap_err(),
            Error::SinPermiso
        ));
        assert!(matches!(
            aplicar_eliminar_tarea(
                c,
                None,
                DEV,
                &PayloadEliminarTarea {
                    id: "T-101".into(),
                    justificacion: String::new()
                },
                AHORA
            )
            .unwrap_err(),
            Error::SinPermiso
        ));
        ajena.creado_por = DEV.into();
        db_tareas::actualizar(c, &ajena).unwrap();

        // No se puede purgar definitivamente una tarea que no está en Papelera.
        assert!(matches!(
            eliminar_definitivamente(c, &autor_lider, "T-101", "2026-11-15T15:00:06Z").unwrap_err(),
            Error::Validacion(_)
        ));

        // Eliminar T-102 primero (más antigua), luego T-101 (más reciente).
        eliminar(
            c,
            &autor_lider,
            "T-102",
            "Duplicada",
            "2026-11-15T15:00:07Z",
        )
        .unwrap();
        let afectadas = eliminar(
            c,
            &autor_lider,
            "T-101",
            "Ya no aplica",
            "2026-11-15T15:00:08Z",
        )
        .unwrap();
        let ids_afectadas: Vec<&str> = afectadas.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids_afectadas, vec!["T-101", "T-101-1"]);

        // T-101 y T-101-1 en Papelera sin pendiente_aprobacion; T-101-2 sigue activa/terminada.
        let p = db_tareas::obtener(c, "T-101").unwrap();
        assert!(p.eliminada);
        assert!(!p.pendiente_aprobacion);
        assert_eq!(p.justificacion_eliminacion.as_deref(), Some("Ya no aplica"));
        assert!(db_tareas::obtener(c, "T-101-1").unwrap().eliminada);
        assert!(!db_tareas::obtener(c, "T-101-2").unwrap().eliminada);

        // Papelera ordenada de la más reciente a la más antigua (a igual fecha por id desc).
        let papelera_ids: Vec<String> = listar_papelera(c)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(papelera_ids, vec!["T-101-1", "T-101", "T-102"]);

        // Notificación #13 al creador (DEV) por T-102, T-101 y T-101-1.
        let notis_dev: Vec<_> = notificaciones::de_usuario(c, DEV)
            .unwrap()
            .into_iter()
            .filter(|n| n.tipo == TipoNotificacion::TareaEliminada)
            .collect();
        assert_eq!(notis_dev.len(), 3);

        // Purga definitiva sobre T-101 borra T-101 y T-101-1 en cascada, dejando T-101-2.
        let purgadas =
            eliminar_definitivamente(c, &autor_lider, "T-101", "2026-11-15T15:00:09Z").unwrap();
        assert_eq!(purgadas.len(), 2);
        assert!(db_tareas::buscar(c, "T-101").unwrap().is_none());
        assert!(db_tareas::buscar(c, "T-101-1").unwrap().is_none());
        assert!(db_tareas::buscar(c, "T-101-2").unwrap().is_some());

        // Máquina B sincroniza y llega al mismo estado.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0, "descartados: {sync:?}");
        assert!(db_tareas::buscar(e.db_b.conexion(), "T-101")
            .unwrap()
            .is_none());
        assert!(db_tareas::buscar(e.db_b.conexion(), "T-101-1")
            .unwrap()
            .is_none());
        assert!(
            db_tareas::obtener(e.db_b.conexion(), "T-102")
                .unwrap()
                .eliminada
        );
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_eliminar_y_purgar() {
        use crate::cm::Comando;
        use crate::comandos::tareas::{
            aprobar_tareas_en, cambiar_estado_en, eliminar_definitivamente_en, eliminar_tarea_en,
            listar_papelera_en, tomar_en,
        };

        correr_entorno_real("103", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            let admin_email = env.admin_fila.email.clone();

            // DEV crea padre T1 con sub1 (activa) y sub2 (terminada), más t2 independiente.
            let grupo = env.crear_con_subtareas(
                DEV,
                Rol::Desarrollador,
                "Padre 103",
                &["Sub activa 103", "Sub terminada 103"],
            );
            let padre_id = grupo[0].id.clone();
            let sub_act_id = grupo[1].id.clone();
            let sub_term_id = grupo[2].id.clone();
            let t2 = env.crear_tarea(DEV, Rol::Desarrollador, "Independiente 103");

            aprobar_tareas_en(
                &env.estado_a,
                &[
                    padre_id.clone(),
                    sub_act_id.clone(),
                    sub_term_id.clone(),
                    t2.id.clone(),
                ],
            )
            .unwrap();

            let tom1 = tomar_en(&env.estado_a, &sub_act_id).unwrap();
            env.registrar_ramas_de(&tom1);
            let rama_sub_act = tom1.last().unwrap().rama_asociada.clone().unwrap();

            let tom_term = tomar_en(&env.estado_a, &sub_term_id).unwrap();
            env.registrar_ramas_de(&tom_term);
            let rama_sub_term = tom_term.last().unwrap().rama_asociada.clone().unwrap();

            let tom2 = tomar_en(&env.estado_a, &t2.id).unwrap();
            env.registrar_ramas_de(&tom2);
            let rama_t2 = tom2[0].rama_asociada.clone().unwrap();
            env.volver_a_dev();

            // Terminamos sub_term_id para comprobar que la cascada NO elimina subtareas terminadas.
            cambiar_estado_en(&env.estado_a, &sub_term_id, EstadoTarea::EnRevision).unwrap();
            cambiar_estado_en(&env.estado_a, &sub_term_id, EstadoTarea::Terminada).unwrap();

            // 1) Soft-delete primero de t2, 25 ms después del padre -> orden más reciente primero en Papelera.
            eliminar_tarea_en(&env.estado_a, &t2.id, "Descartada primero").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(25));
            let en_papelera =
                eliminar_tarea_en(&env.estado_a, &padre_id, "Padre descartado después").unwrap();
            assert_eq!(en_papelera.len(), 2);
            assert!(en_papelera.iter().all(|t| t.eliminada));
            assert!(
                !env.estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &sub_term_id))
                    .unwrap()
                    .eliminada,
                "la subtarea terminada no debe eliminarse por cascada"
            );

            let papelera = listar_papelera_en(&env.estado_a).unwrap();
            assert_eq!(papelera.len(), 3);
            let pos_padre = papelera.iter().position(|t| t.id == padre_id).unwrap();
            let pos_t2 = papelera.iter().position(|t| t.id == t2.id).unwrap();
            assert!(
                pos_padre < pos_t2,
                "Papelera debe venir ordenada de la más reciente a la más antigua"
            );

            // Máquina B sincroniza Papelera, no-cascada a terminada y notificación TareaEliminada a DEV.
            env.sincronizar_b();
            let pap_b = db_tareas::listar_papelera(env.db_b.conexion()).unwrap();
            assert_eq!(pap_b.len(), 3);
            assert!(
                !db_tareas::obtener(env.db_b.conexion(), &sub_term_id)
                    .unwrap()
                    .eliminada
            );
            let notis_elim = notificaciones::de_usuario(env.db_b.conexion(), DEV)
                .unwrap()
                .into_iter()
                .filter(|n| n.tipo == TipoNotificacion::TareaEliminada)
                .count();
            assert!(
                notis_elim >= 2,
                "DEV debe recibir notificación por sus tareas eliminadas, recibidas: {notis_elim}"
            );

            // Admin también participa si creó tareas; aseguramos estado limpio en A.
            assert_eq!(env.admin_fila.email, admin_email);

            // 2) Purga definitiva: borra filas de Papelera en SQLite y purga ramas en Unity VC.
            let purgadas_p = eliminar_definitivamente_en(&env.estado_a, &padre_id).unwrap();
            assert_eq!(purgadas_p.tareas.len(), 2);
            let purgadas_2 = eliminar_definitivamente_en(&env.estado_a, &t2.id).unwrap();
            assert_eq!(purgadas_2.tareas.len(), 1);
            assert!(purgadas_2.ramas_sin_borrar.is_empty());

            for id_gone in [&padre_id, &sub_act_id, &t2.id] {
                assert!(env
                    .estado_a
                    .con_db(|db| db_tareas::buscar(db.conexion(), id_gone))
                    .unwrap()
                    .is_none());
            }
            for rama in [&rama_sub_act, &rama_t2] {
                let corto = rama.rsplit('/').next().unwrap();
                let salida = Comando::cm()
                    .args(["find", "branch"])
                    .arg(format!(
                        "where name='{corto}' on repository '{}'",
                        env.repo_cm
                    ))
                    .args(["--format={name}", "--nototal"])
                    .exigir_exito(&env.estado_a)
                    .unwrap_or_default();
                assert!(
                    !salida.lines().any(|l| l.trim() == rama.as_str()),
                    "la rama {rama} debió purgarse en Unity VC, salida: {salida}"
                );
            }
            // La subtarea terminada y su rama siguen vivas.
            assert!(env
                .estado_a
                .con_db(|db| db_tareas::buscar(db.conexion(), &sub_term_id))
                .unwrap()
                .is_some());
            let corto_term = rama_sub_term.rsplit('/').next().unwrap();
            let vive_term = Comando::cm()
                .args(["find", "branch"])
                .arg(format!(
                    "where name='{corto_term}' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={name}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap_or_default();
            assert!(
                vive_term.lines().any(|l| l.trim() == rama_sub_term.as_str()),
                "la rama terminada {rama_sub_term} debió permanecer en Unity VC, salida: {vive_term}"
            );

            // Máquina B sincroniza la purga definitiva vía OneDrive.
            env.sincronizar_b();
            assert!(db_tareas::buscar(env.db_b.conexion(), &padre_id)
                .unwrap()
                .is_none());
            assert!(db_tareas::buscar(env.db_b.conexion(), &sub_act_id)
                .unwrap()
                .is_none());
            assert!(db_tareas::buscar(env.db_b.conexion(), &t2.id)
                .unwrap()
                .is_none());
            assert!(db_tareas::buscar(env.db_b.conexion(), &sub_term_id)
                .unwrap()
                .is_some());
        });
    }

    #[test]
    fn deteccion_local_y_cierre_por_deteccion_viajan_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        crear(c, &autor_dev, &datos_base("Tarea polling"), AHORA, HOY).unwrap();
        assert!(actualizar_deteccion_local(c, "T-101", Some(12), true).unwrap());
        // Llamar de nuevo con los mismos datos no vuelve a mutar.
        assert!(!actualizar_deteccion_local(c, "T-101", Some(12), true).unwrap());

        let t = db_tareas::obtener(c, "T-101").unwrap();
        assert_eq!(t.ultimo_changeset_visto, Some(12));
        assert!(t.modificada);

        let cerrada =
            cerrar_por_deteccion(c, &autor_dev, "T-101", "2026-11-15T15:00:01Z", HOY).unwrap();
        assert_eq!(cerrada.estado, EstadoTarea::Terminada);
        assert_eq!(cerrada.fecha_completada.as_deref(), Some(HOY));
        assert!(!cerrada.modificada);

        // Máquina B sincroniza y recibe la terminación automática.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        let en_b = db_tareas::obtener(e.db_b.conexion(), "T-101").unwrap();
        assert_eq!(en_b.estado, EstadoTarea::Terminada);
        assert_eq!(en_b.fecha_completada.as_deref(), Some(HOY));
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_polling_unity_vc() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::tomar_en;
        use crate::ramas;

        correr_entorno_real("104", |env| {
            let admin_email = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 104",
                &["Sub polling 104"],
            );
            let padre_id = grupo[0].id.clone();
            let sub_id = grupo[1].id.clone();

            let tomadas = tomar_en(&env.estado_a, &sub_id).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_sub = tomadas[1].rama_asociada.clone().unwrap();

            // 1) Check-in externo en la rama de la subtarea -> detecta rama actual y check-in nuevo (`modificada`).
            env.commit_real(
                "polling_104.txt",
                "prueba polling 104",
                "Commit externo polling 104",
            );

            let resumen = revisar_actualizaciones_en(&env.estado_a, Some(&sub_id)).unwrap();
            assert_eq!(resumen.rama_actual.as_deref(), Some(rama_sub.as_str()));
            assert_eq!(resumen.tareas_modificadas, vec![sub_id.clone()]);
            assert!(resumen.tareas_cerradas.is_empty());

            let (sub_despues, cs_lista) = env
                .estado_a
                .con_db(|db| {
                    Ok((
                        db_tareas::obtener(db.conexion(), &sub_id)?,
                        commits::de_tarea(db.conexion(), &sub_id)?,
                    ))
                })
                .unwrap();
            assert!(sub_despues.modificada);
            assert!(sub_despues.ultimo_changeset_visto.is_some());
            assert!(cs_lista
                .iter()
                .any(|c| c.mensaje.contains("Commit externo polling 104")));

            // 2) Merge real de la rama de subtarea hacia su rama padre (sin tocar /main/dev)
            //    -> polling detecta rama cerrada, pasa a terminada y emite `tarea_cerrada_por_deteccion`.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            Comando::cm()
                .args([
                    "merge",
                    &format!("br:{rama_sub}@{}", env.repo_cm),
                    "--merge",
                ])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            Comando::cm()
                .args(["checkin", "--all", "-c=Merge subtarea a padre 104"])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            let cierre = revisar_actualizaciones_en(&env.estado_a, Some(&sub_id)).unwrap();
            assert_eq!(cierre.rama_actual.as_deref(), Some(rama_padre.as_str()));
            assert_eq!(cierre.tareas_cerradas, vec![sub_id.clone()]);

            let sub_final = env
                .estado_a
                .con_db(|db| db_tareas::obtener(db.conexion(), &sub_id))
                .unwrap();
            assert_eq!(sub_final.estado, EstadoTarea::Terminada);
            assert!(sub_final.fecha_completada.is_some());
            assert!(!sub_final.modificada);
            let padre_final = env
                .estado_a
                .con_db(|db| db_tareas::obtener(db.conexion(), &padre_id))
                .unwrap();
            assert_eq!(padre_final.estado, EstadoTarea::EnRevision);

            // 3) Máquina B sincroniza vía OneDrive el evento `tarea_cerrada_por_deteccion`.
            env.sincronizar_b();
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &sub_id)
                    .unwrap()
                    .estado,
                EstadoTarea::Terminada
            );
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &padre_id)
                    .unwrap()
                    .estado,
                EstadoTarea::EnRevision
            );
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_cambios_entrantes() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::cm::Comando;
        use crate::comandos::tareas::tomar_en;
        use crate::entrantes;
        use crate::ramas;

        correr_entorno_real("110", |env| {
            let admin_email = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 110",
                &["Sub A 110", "Sub B 110"],
            );
            let (padre_id, sub_a, sub_b) = (
                grupo[0].id.clone(),
                grupo[1].id.clone(),
                grupo[2].id.clone(),
            );

            let tomadas = tomar_en(&env.estado_a, &sub_a).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_a = tomadas[1].rama_asociada.clone().unwrap();
            env.commit_real("entrante_a_110.txt", "a 110", "Check-in A 110");
            let tomadas_b = tomar_en(&env.estado_a, &sub_b).unwrap();
            env.registrar_ramas_de(&tomadas_b);
            let rama_b = tomadas_b
                .iter()
                .find(|t| t.id == sub_b)
                .and_then(|t| t.rama_asociada.clone())
                .unwrap();
            env.commit_real("entrante_b_110.txt", "b 110", "Check-in B 110");

            // Workspace en la rama padre, al día: nada entrante.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            let inicio = entrantes::consultar_en(&env.estado_a, &padre_id).unwrap();
            assert!(inicio.en_rama);
            assert!(inicio.changesets.is_empty());

            // Las dos subtareas se mergean a la rama padre del lado del servidor.
            for rama in [&rama_a, &rama_b] {
                Comando::cm()
                    .args(["merge", &format!("br:{rama}@{}", env.repo_cm)])
                    .arg(format!("--to=br:{rama_padre}@{}", env.repo_cm))
                    .args(["--merge", "-c=Merge subtarea 110"])
                    .exigir_exito(&env.estado_a)
                    .unwrap();
            }
            let atrasado = entrantes::consultar_en(&env.estado_a, &padre_id).unwrap();
            assert!(atrasado.en_rama);
            assert_eq!(atrasado.changesets.len(), 2, "{atrasado:?}");
            assert_eq!(
                atrasado
                    .changesets
                    .iter()
                    .map(|c| c.tarea_origen.clone())
                    .collect::<Vec<_>>(),
                vec![Some(sub_a.clone()), Some(sub_b.clone())]
            );
            assert_eq!(
                atrasado.cabeza,
                atrasado.changesets.last().map(|c| c.changeset)
            );
            assert!(!env.ws_ruta.join("entrante_a_110.txt").exists());

            // Desde otra tarea (el workspace no está en su rama) no se puede unir.
            let otra = entrantes::consultar_en(&env.estado_a, &sub_a).unwrap();
            assert!(!otra.en_rama && otra.changesets.is_empty());
            assert!(entrantes::unir_en(&env.estado_a, &sub_a).is_err());

            // Con cambios sin check-in se rechaza y no se toca el workspace.
            std::fs::write(env.ws_ruta.join("LEEME.txt"), "cambio local 110").unwrap();
            let err = entrantes::unir_en(&env.estado_a, &padre_id).unwrap_err();
            assert_eq!(err.codigo(), "validacion", "{err:?}");
            ramas::descartar_cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();

            // Unir trae todo: workspace en la cabeza, ambos archivos y nada pendiente.
            let unido = entrantes::unir_en(&env.estado_a, &padre_id).unwrap();
            assert!(unido.changesets.is_empty(), "{unido:?}");
            assert!(env.ws_ruta.join("entrante_a_110.txt").exists());
            assert!(env.ws_ruta.join("entrante_b_110.txt").exists());
            let ws = rama_actual_workspace(&env.estado_a, &env.ws_ruta).unwrap();
            assert_eq!(ws.changeset, atrasado.cabeza);
            println!(
                "Cambios entrantes reales: 2 merges ({sub_a}, {sub_b}) detectados y unidos con cm update; rechazos sin rama y con pendientes OK"
            );
        });
    }

    #[test]
    fn proponer_sumar_aprobar_y_rechazar_ediciones_pendientes() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };

        let mut d_vacio = datos_base("Original 102");
        d_vacio.detalles = String::new();
        crear(c, &autor_lider, &d_vacio, AHORA, HOY).unwrap();
        crear(c, &autor_lider, &datos_base("En curso"), AHORA, HOY).unwrap();
        crear(c, &autor_lider, &datos_base("Aprobar lote A"), AHORA, HOY).unwrap();
        crear(c, &autor_lider, &datos_base("Aprobar lote B"), AHORA, HOY).unwrap();

        cambiar_estado(
            c,
            &autor_lider,
            "T-102",
            EstadoTarea::EnProduccion,
            "2026-11-15T15:01:00Z",
        )
        .unwrap();
        assert!(proponer_edicion(
            c,
            &autor_dev,
            "T-102",
            "No debe",
            "",
            None,
            "2026-11-15T15:02:00Z",
            HOY
        )
        .is_err());

        // Primera edición sobre T-101 (detalles vacíos originalmente): aplica de inmediato y guarda lo anterior.
        let r1 = proponer_edicion(
            c,
            &autor_dev,
            "T-101",
            "Editada v1",
            "Nuevos detalles",
            Some("Clarificar alcance"),
            "2026-11-15T15:03:00Z",
            HOY,
        )
        .unwrap();
        assert_eq!(r1.tarea.titulo, "Editada v1");
        assert_eq!(r1.tarea.detalles, "Nuevos detalles");
        assert!(r1.tarea.edicion_pendiente);
        assert_eq!(r1.edicion.campos_anteriores["titulo"], "Original 102");
        assert_eq!(r1.edicion.campos_anteriores["detalles"], "");

        // Segunda edición se suma conservando el valor anterior original ("Original 102" y "").
        let r2 = proponer_edicion(
            c,
            &autor_dev,
            "T-101",
            "Editada v2",
            "Nuevos detalles",
            None,
            "2026-11-15T15:04:00Z",
            HOY,
        )
        .unwrap();
        assert_eq!(r2.edicion.id, r1.edicion.id);
        assert_eq!(listar_ediciones_pendientes(c).unwrap().len(), 1);
        assert_eq!(r2.edicion.campos_anteriores["titulo"], "Original 102");
        assert_eq!(r2.edicion.campos_nuevos["titulo"], "Editada v2");

        // Desarrollador no puede aprobar ni rechazar.
        assert!(matches!(
            aprobar_modificacion(c, &autor_dev, "T-101", "2026-11-15T15:05:00Z").unwrap_err(),
            Error::SinPermiso
        ));
        assert!(matches!(
            rechazar_modificacion(c, &autor_dev, "T-101", "2026-11-15T15:05:00Z").unwrap_err(),
            Error::SinPermiso
        ));

        // Rechazar T-101 restaura título y detalles vacíos originales, y borra la fila pendiente.
        let revertida =
            rechazar_modificacion(c, &autor_lider, "T-101", "2026-11-15T15:06:00Z").unwrap();
        assert_eq!(revertida.titulo, "Original 102");
        assert_eq!(revertida.detalles, "");
        assert!(!revertida.edicion_pendiente);

        // T-103 y T-104 se proponen y se aprueban en lote.
        proponer_edicion(
            c,
            &autor_dev,
            "T-103",
            "Lote A v1",
            "",
            None,
            "2026-11-15T15:07:00Z",
            HOY,
        )
        .unwrap();
        proponer_edicion(
            c,
            &autor_dev,
            "T-104",
            "Lote B v1",
            "Con detalle",
            None,
            "2026-11-15T15:08:00Z",
            HOY,
        )
        .unwrap();
        let tras_lote = aprobar_modificaciones(
            c,
            &autor_lider,
            &["T-103".into(), "T-104".into()],
            "2026-11-15T15:09:00Z",
        )
        .unwrap();
        assert!(tras_lote.iter().all(|t| !t.edicion_pendiente));
        assert!(listar_ediciones_pendientes(c).unwrap().is_empty());

        // Máquina B sincroniza vía ops/ y converge exactamente con A.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        let t1_b = db_tareas::obtener(e.db_b.conexion(), "T-101").unwrap();
        assert_eq!(t1_b.titulo, "Original 102");
        assert_eq!(t1_b.detalles, "");
        assert!(!t1_b.edicion_pendiente);
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-103")
                .unwrap()
                .titulo,
            "Lote A v1"
        );
        assert!(listar_ediciones_pendientes(e.db_b.conexion())
            .unwrap()
            .is_empty());
        assert!(notificaciones::de_usuario(e.db_b.conexion(), LIDER)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::EdicionPendiente && n.accionable));
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_ediciones_pendientes() {
        use crate::comandos::tareas::{
            aprobar_modificacion_en, aprobar_modificaciones_en, asignar_en, cambiar_estado_en,
            listar_ediciones_pendientes_en, proponer_edicion_en, rechazar_modificacion_en,
        };

        correr_entorno_real("102", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            env.crear_usuario(LIDER, Rol::Lider);
            let admin_email = env.admin_fila.email.clone();

            let t1 = env.crear_tarea(&admin_email, Rol::Administrador, "Original 102");
            let t2 = env.crear_tarea(&admin_email, Rol::Administrador, "En produccion 102");
            let t3 = env.crear_tarea(&admin_email, Rol::Administrador, "Aprobar indiv 102");
            let t4 = env.crear_tarea(&admin_email, Rol::Administrador, "Aprobar lote 102");

            // T2 tomada (en Unity VC) y en producción: no acepta `proponer_edicion`.
            let asg2 = asignar_en(&env.estado_a, &t2.id, DEV).unwrap();
            env.registrar_ramas_de(&asg2);
            cambiar_estado_en(&env.estado_a, &t2.id, EstadoTarea::EnProduccion).unwrap();
            env.estado_a.fijar_usuario(Some(DEV));
            assert!(proponer_edicion_en(&env.estado_a, &t2.id, "No valida", "", None).is_err());

            // 1) Primera edición por DEV sobre T1 (Sin asignar, detalles inicialmente vacíos "").
            let r1 = proponer_edicion_en(
                &env.estado_a,
                &t1.id,
                "Editada 102 v1",
                "Detalles 102",
                Some("Ajuste inicial"),
            )
            .unwrap();
            assert!(r1.tarea.edicion_pendiente);
            assert_eq!(r1.edicion.campos_anteriores["titulo"], "Original 102");
            assert_eq!(r1.edicion.campos_anteriores["detalles"], "");

            // Máquina B sincroniza edición pendiente inmediata y notificación accionable para Líder/Admin.
            env.sincronizar_b();
            let t1_b = db_tareas::obtener(env.db_b.conexion(), &t1.id).unwrap();
            assert_eq!(t1_b.titulo, "Editada 102 v1");
            assert!(t1_b.edicion_pendiente);
            assert!(notificaciones::de_usuario(env.db_b.conexion(), LIDER)
                .unwrap()
                .iter()
                .any(|n| n.tipo == TipoNotificacion::EdicionPendiente && n.accionable));

            // 2) Segunda edición se suma conservando valores anteriores originales.
            std::thread::sleep(std::time::Duration::from_millis(20));
            let r2 = proponer_edicion_en(
                &env.estado_a,
                &t1.id,
                "Editada 102 v2",
                "Detalles 102",
                Some("Segundo ajuste"),
            )
            .unwrap();
            assert_eq!(r2.edicion.id, r1.edicion.id);
            assert_eq!(
                listar_ediciones_pendientes_en(&env.estado_a).unwrap().len(),
                1
            );
            assert_eq!(r2.edicion.campos_anteriores["titulo"], "Original 102");
            assert_eq!(r2.edicion.campos_anteriores["detalles"], "");

            // DEV no puede aprobar ni rechazar modificaciones.
            assert!(aprobar_modificacion_en(&env.estado_a, &t1.id).is_err());
            assert!(rechazar_modificacion_en(&env.estado_a, &t1.id).is_err());

            // T3 (asignada en Por hacer) y T4 (Sin asignar) reciben ediciones pendientes.
            env.estado_a.fijar_usuario(Some(&admin_email));
            let asg3 = asignar_en(&env.estado_a, &t3.id, DEV).unwrap();
            env.registrar_ramas_de(&asg3);
            env.estado_a.fijar_usuario(Some(DEV));
            std::thread::sleep(std::time::Duration::from_millis(20));
            proponer_edicion_en(&env.estado_a, &t3.id, "T3 aprobada", "Det T3", None).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            proponer_edicion_en(&env.estado_a, &t4.id, "T4 aprobada lote", "", None).unwrap();

            // 3) Líder rechaza T1 (restaura título y detalles vacíos), aprueba T3 individual y T4 en lote.
            env.estado_a.fijar_usuario(Some(LIDER));
            let rev1 = rechazar_modificacion_en(&env.estado_a, &t1.id).unwrap();
            assert_eq!(rev1.titulo, "Original 102");
            assert_eq!(rev1.detalles, "");
            assert!(!rev1.edicion_pendiente);

            let apr3 = aprobar_modificacion_en(&env.estado_a, &t3.id).unwrap();
            assert_eq!(apr3.titulo, "T3 aprobada");
            assert!(!apr3.edicion_pendiente);

            let lista_lote =
                aprobar_modificaciones_en(&env.estado_a, std::slice::from_ref(&t4.id)).unwrap();
            assert!(lista_lote
                .iter()
                .find(|t| t.id == t4.id)
                .map(|t| !t.edicion_pendiente && t.titulo == "T4 aprobada lote")
                .unwrap());
            assert!(listar_ediciones_pendientes_en(&env.estado_a)
                .unwrap()
                .is_empty());

            // 4) Máquina B sincroniza vía OneDrive el rechazo (restaurado) y aprobaciones.
            env.sincronizar_b();
            let t1_final_b = db_tareas::obtener(env.db_b.conexion(), &t1.id).unwrap();
            assert_eq!(t1_final_b.titulo, "Original 102");
            assert_eq!(t1_final_b.detalles, "");
            assert!(!t1_final_b.edicion_pendiente);
            let t3_final_b = db_tareas::obtener(env.db_b.conexion(), &t3.id).unwrap();
            assert_eq!(t3_final_b.titulo, "T3 aprobada");
            assert!(!t3_final_b.edicion_pendiente);
            assert!(ediciones::listar(env.db_b.conexion()).unwrap().is_empty());
        });
    }

    #[test]
    fn checkin_desde_branchboard_y_guardia_de_rama() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };

        crear_con_subtareas(
            c,
            &autor_lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Padre 105".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![DatosSubtareaNueva {
                    tipo: TipoTarea::Audio,
                    titulo: "Sub 105".into(),
                    detalles: String::new(),
                }],
            },
            AHORA,
            HOY,
        )
        .unwrap();

        tomar(
            c,
            &autor_lider,
            "T-101-1",
            |_| {
                Ok(vec![
                    (
                        "T-101".into(),
                        Rama {
                            id: 1,
                            name: "/main/dev/T-101-padre-105".into(),
                            head_changeset: 10,
                        },
                    ),
                    (
                        "T-101-1".into(),
                        Rama {
                            id: 2,
                            name: "/main/dev/T-101-padre-105/T-101-1-sub-105".into(),
                            head_changeset: 11,
                        },
                    ),
                ])
            },
            "2026-11-15T15:01:00Z",
        )
        .unwrap();

        // No permite check-in si no es responsable, si es rama padre con subtareas ni tipo SinDefinir.
        assert!(matches!(
            tarea_para_checkin(c, DEV, "/main/dev/T-101-padre-105/T-101-1-sub-105").unwrap_err(),
            Error::SinPermiso
        ));
        assert!(tarea_para_checkin(c, LIDER, "/main/dev/T-101-padre-105").is_err());
        assert!(armar_comentario_checkin("Titulo", "", TipoTarea::SinDefinir).is_err());
        assert!(armar_comentario_checkin("   ", "Desc", TipoTarea::Audio).is_err());
        assert_eq!(
            armar_comentario_checkin("  Audio final ", " Con reverb ", TipoTarea::Audio).unwrap(),
            "Audio final\n\nCon reverb"
        );
        assert_eq!(
            rama_para_cambiar(c, "T-101-1").unwrap(),
            "/main/dev/T-101-padre-105/T-101-1-sub-105"
        );

        let commit = registrar_checkin(
            c,
            &autor_lider,
            &DatosCheckin {
                tarea_id: "T-101-1",
                changeset: 25,
                titulo: "Audio final",
                descripcion: "Con reverb",
                tipo: TipoTarea::Audio,
            },
            "2026-11-15T15:02:00Z",
            "2026-11-15T10:02:00",
        )
        .unwrap();
        assert_eq!(commit.id, "C-T-101-1-25");
        assert_eq!(commit.tipo, Some(TipoTarea::Audio));
        for id in ["T-101-1", "T-101"] {
            assert_eq!(
                db_tareas::obtener(c, id).unwrap().estado,
                EstadoTarea::EnProduccion
            );
        }
        assert_eq!(
            db_tareas::obtener(c, "T-101-1")
                .unwrap()
                .ultimo_changeset_visto,
            Some(25)
        );

        // Máquina B sincroniza vía ops/ y conserva tipo y ultimo_changeset_visto.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        let cs_b = commits::de_tarea(e.db_b.conexion(), "T-101-1").unwrap();
        assert_eq!(cs_b.len(), 1);
        assert_eq!(cs_b[0].tipo, Some(TipoTarea::Audio));
        assert_eq!(cs_b[0].descripcion.as_deref(), Some("Con reverb"));
        for id in ["T-101-1", "T-101"] {
            assert_eq!(
                db_tareas::obtener(e.db_b.conexion(), id).unwrap().estado,
                EstadoTarea::EnProduccion
            );
        }
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-101-1")
                .unwrap()
                .ultimo_changeset_visto,
            Some(25)
        );
    }

    #[test]
    fn checkins_detectados_reparan_por_hacer_y_sincronizan_sin_duplicar() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        crear(c, &autor, &datos_base("Rama Pruebas"), AHORA, HOY).unwrap();
        assert!(!iniciar_por_checkin_detectado(c, &autor, "T-101", AHORA).unwrap());
        tomar(
            c,
            &autor,
            "T-101",
            |_| {
                Ok(vec![(
                    "T-101".into(),
                    Rama {
                        id: 1,
                        name: "/main/dev/T-101-prueba".into(),
                        head_changeset: 127,
                    },
                )])
            },
            AHORA,
        )
        .unwrap();
        assert!(!iniciar_por_checkin_detectado(c, &autor, "T-101", AHORA).unwrap());
        let lista: Vec<_> = [128, 129]
            .into_iter()
            .map(|changeset_id| crate::servidor::Changeset {
                changeset_id,
                owner: LIDER.into(),
                date: "2026-11-15T15:01:00Z".into(),
                comment: Some(format!("Check-in {changeset_id}")),
                parent_changeset_id: None,
            })
            .collect();
        crate::checkins::guardar_changesets(c, "T-101", &lista).unwrap();
        actualizar_deteccion_local(c, "T-101", Some(129), true).unwrap();
        assert_eq!(
            db_tareas::obtener(c, "T-101").unwrap().estado,
            EstadoTarea::PorHacer
        );
        // Exactamente el caso antiguo: los dos commits y el marcador ya existen, no hay nuevos.
        assert_eq!(
            crate::checkins::guardar_changesets(c, "T-101", &lista).unwrap(),
            0
        );
        assert!(iniciar_por_checkin_detectado(c, &autor, "T-101", "2026-11-15T15:02:00Z").unwrap());
        assert_eq!(
            db_tareas::obtener(c, "T-101").unwrap().estado,
            EstadoTarea::EnProduccion
        );
        assert_eq!(commits::de_tarea(c, "T-101").unwrap().len(), 2);
        let cantidad = || {
            c.query_row("SELECT COUNT(*) FROM eventos_aplicados", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        let antes = cantidad();
        assert!(!iniciar_por_checkin_detectado(c, &autor, "T-101", AHORA).unwrap());
        assert_eq!(cantidad(), antes, "no publica de nuevo cada polling");
        assert_eq!(e.sincronizar_b().descartados, 0);
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), "T-101")
                .unwrap()
                .estado,
            EstadoTarea::EnProduccion
        );
        assert_eq!(
            commits::de_tarea(e.db_b.conexion(), "T-101").unwrap()[0].hash,
            "129"
        );
        // Ni la reparación ni un evento de check-in tardío retroceden estados avanzados.
        for estado in [EstadoTarea::EnRevision, EstadoTarea::Terminada] {
            let mut tarea = db_tareas::obtener(c, "T-101").unwrap();
            tarea.estado = estado;
            db_tareas::actualizar(c, &tarea).unwrap();
            assert!(!iniciar_por_checkin_detectado(c, &autor, "T-101", AHORA).unwrap());
            let commit = commits::de_tarea(c, "T-101").unwrap().pop().unwrap();
            aplicar_hacer_checkin(
                c,
                &PayloadHacerCheckin {
                    commit,
                    changeset: 129,
                },
            )
            .unwrap();
            assert_eq!(db_tareas::obtener(c, "T-101").unwrap().estado, estado);
        }
        let mut tarea = db_tareas::obtener(c, "T-101").unwrap();
        tarea.estado = EstadoTarea::PorHacer;
        tarea.eliminada = true;
        db_tareas::actualizar(c, &tarea).unwrap();
        assert!(!iniciar_por_checkin_detectado(c, &autor, "T-101", AHORA).unwrap());
    }

    #[test]
    fn traer_y_devolver_cambios_reglas_y_viajan_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        for titulo in ["Origen prestamo", "Destino prestamo", "Sin rama"] {
            crear(c, &autor_lider, &datos_base(titulo), AHORA, HOY).unwrap();
        }
        // T-101 = origen; T-102 = destino; T-103 = sin rama.
        let mut con_rama = vec![
            ("T-101", "/main/dev/T-101-origen"),
            ("T-102", "/main/dev/T-102-destino"),
        ];
        for (id, rama) in con_rama.drain(..) {
            tomar(
                c,
                &autor_dev,
                id,
                |_| {
                    Ok(vec![(
                        id.into(),
                        Rama {
                            id: 1,
                            name: rama.into(),
                            head_changeset: 5,
                        },
                    )])
                },
                AHORA,
            )
            .unwrap();
        }

        // Origen en producción sin commits y origen en 'por hacer' se rechazan.
        assert!(preparar_traer_cambios(c, &autor_dev, "T-102", "T-101", None).is_err());
        assert!(preparar_traer_cambios(c, &autor_dev, "T-102", "T-102", None).is_err());
        assert!(preparar_traer_cambios(c, &autor_dev, "T-103", "T-101", None).is_err());

        // Origen pasa a producción con commit 12; destino sigue en 'por hacer' (ya tomada) -> permitido.
        cambiar_estado(c, &autor_dev, "T-101", EstadoTarea::EnProduccion, AHORA).unwrap();
        assert!(preparar_traer_cambios(c, &autor_dev, "T-102", "T-101", None).is_err());
        commits::guardar(
            c,
            &commits::Commit {
                id: "C-1".into(),
                tarea_id: "T-101".into(),
                hash: "12".into(),
                mensaje: "Base 101".into(),
                descripcion: None,
                tipo: Some(TipoTarea::Scripting),
                autor: DEV.into(),
                fecha: HOY.into(),
            },
        )
        .unwrap();
        assert!(preparar_traer_cambios(c, &autor_dev, "T-102", "T-101", Some("abc")).is_err());

        let (info, cs) =
            preparar_traer_cambios(c, &autor_dev, "T-102", "T-101", Some("cs:12")).unwrap();
        assert_eq!(info.rama_destino, "/main/dev/T-102-destino");
        assert_eq!(info.rama_origen, "/main/dev/T-101-origen");
        assert_eq!(cs, Some(12));

        // En EnRevision solo Líder/Admin pueden traer cambios.
        cambiar_estado(c, &autor_dev, "T-102", EstadoTarea::EnRevision, AHORA).unwrap();
        assert!(matches!(
            preparar_traer_cambios(c, &autor_dev, "T-102", "T-101", None).unwrap_err(),
            Error::SinPermiso
        ));
        assert!(preparar_traer_cambios(c, &autor_lider, "T-102", "T-101", None).is_ok());

        // Registrar préstamo viaja por ops/ guardando changeset_merge y archivos.
        let p = registrar_traer_cambios(
            c,
            &autor_lider,
            &DatosTraerCambios {
                destino_id: "T-102",
                origen_id: "T-101",
                hash: Some("12"),
                changeset_merge: 30,
                archivos: vec!["Assets/Combate.cs".into()],
            },
            "2026-11-15T16:00:00Z",
        )
        .unwrap();
        assert_eq!(p.changeset_merge, Some(30));
        assert_eq!(p.archivos, vec!["Assets/Combate.cs".to_string()]);
        assert_eq!(
            db_tareas::obtener(c, "T-102")
                .unwrap()
                .ultimo_changeset_visto,
            Some(30)
        );
        // No permite repetir exactamente el mismo préstamo vigente.
        assert!(preparar_traer_cambios(c, &autor_lider, "T-102", "T-101", Some("12")).is_err());

        // Desarrollador no puede devolver en EnRevision; si hay archivos_tocados también bloquea.
        assert!(matches!(
            preparar_devolver_cambios(c, &autor_dev, &p.id).unwrap_err(),
            Error::SinPermiso
        ));
        commits::marcar_tocados(c, &p.id, &["Assets/Combate.cs".into()]).unwrap();
        assert!(preparar_devolver_cambios(c, &autor_lider, &p.id).is_err());
        commits::marcar_tocados(c, &p.id, &[]).unwrap();
        assert!(preparar_devolver_cambios(c, &autor_lider, &p.id).is_ok());

        e.sincronizar_b();
        let pb = listar_cambios_prestados(e.db_b.conexion(), Some("T-102")).unwrap();
        assert_eq!(pb.len(), 1);
        assert_eq!(pb[0].changeset_merge, Some(30));

        let devuelto =
            registrar_devolver_cambios(c, &autor_lider, &p.id, "2026-11-15T16:05:00Z").unwrap();
        assert_eq!(devuelto.quitado_por.as_deref(), Some(LIDER));
        assert!(commits::prestamos_vigentes(c, "T-102").unwrap().is_empty());

        e.sincronizar_b();
        let hist_b = listar_cambios_prestados(e.db_b.conexion(), None).unwrap();
        assert_eq!(hist_b.len(), 1);
        assert!(hist_b[0].quitado_en.is_some());
    }

    #[test]
    fn detectar_y_eliminar_cambios_ajenos_bloquean_terminada_y_viajan_por_ops() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let autor_dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };

        for titulo in ["Origen 109", "Destino 109"] {
            crear(c, &autor_lider, &datos_base(titulo), AHORA, HOY).unwrap();
        }
        for (id, rama) in [
            ("T-101", "/main/dev/T-101-origen"),
            ("T-102", "/main/dev/T-102-destino"),
        ] {
            tomar(
                c,
                &autor_dev,
                id,
                |_| {
                    Ok(vec![(
                        id.into(),
                        Rama {
                            id: 1,
                            name: rama.into(),
                            head_changeset: 5,
                        },
                    )])
                },
                "2026-11-15T16:01:00Z",
            )
            .unwrap();
        }

        let prestamo = registrar_traer_cambios(
            c,
            &autor_dev,
            &DatosTraerCambios {
                destino_id: "T-102",
                origen_id: "T-101",
                hash: None,
                changeset_merge: 30,
                archivos: vec!["Assets/Player.cs".into(), "Assets/HUD.png".into()],
            },
            "2026-11-15T16:02:00Z",
        )
        .unwrap();

        // Cruce con pendientes de Windows (`\` / mayúsculas) y check-in <= 30 ignorado.
        assert!(!actualizar_tocados_de_prestamos(
            c,
            "T-102",
            Some(&[]),
            &[(30, vec!["Assets/Player.cs".into()])]
        )
        .unwrap());
        assert!(actualizar_tocados_de_prestamos(
            c,
            "T-102",
            Some(&["assets\\player.cs".into(), "Assets/Propio.cs".into()]),
            &[(31, vec!["Assets/HUD.png".into()])]
        )
        .unwrap());
        let p_tocado = commits::obtener_prestamo(c, &prestamo.id).unwrap();
        assert_eq!(
            p_tocado.archivos_tocados,
            vec!["Assets/HUD.png".to_string(), "Assets/Player.cs".to_string()]
        );

        // Si polling corre desde otra rama (`None`), no borra los tocados detectados.
        assert!(!actualizar_tocados_de_prestamos(c, "T-102", None, &[]).unwrap());
        assert_eq!(
            commits::obtener_prestamo(c, &prestamo.id)
                .unwrap()
                .archivos_tocados
                .len(),
            2
        );

        // Bloquea pasar a Terminada (aunque tuviera que fallar antes incluso que el préstamo) y rechaza sin tocados tras limpiar.
        cambiar_estado(
            c,
            &autor_dev,
            "T-102",
            EstadoTarea::EnRevision,
            "2026-11-15T16:03:00Z",
        )
        .unwrap();
        let err_term = cambiar_estado(
            c,
            &autor_lider,
            "T-102",
            EstadoTarea::Terminada,
            "2026-11-15T16:04:00Z",
        )
        .unwrap_err();
        assert!(
            err_term.to_string().contains("cambios ajenos"),
            "{err_term}"
        );

        // Desarrollador no puede eliminar en EnRevision; Líder sí y viaja por ops/.
        assert!(matches!(
            preparar_eliminar_cambios_ajenos(c, &autor_dev, &prestamo.id).unwrap_err(),
            Error::SinPermiso
        ));
        assert!(preparar_eliminar_cambios_ajenos(c, &autor_lider, &prestamo.id).is_ok());

        assert_eq!(e.sincronizar_b().descartados, 0);
        let limpio = registrar_eliminar_cambios_ajenos(
            c,
            &autor_lider,
            &prestamo.id,
            Some(32),
            "2026-11-15T16:10:00Z",
        )
        .unwrap();
        assert!(limpio.archivos_tocados.is_empty());
        assert_eq!(limpio.changeset_limpio, Some(32));
        // Poll posterior con cs 31 (anterior a 32) NO vuelve a marcar tocados.
        assert!(!actualizar_tocados_de_prestamos(
            c,
            "T-102",
            Some(&[]),
            &[(31, vec!["Assets/HUD.png".into()])]
        )
        .unwrap());

        assert_eq!(e.sincronizar_b().descartados, 0);
        let pb = commits::obtener_prestamo(e.db_b.conexion(), &prestamo.id).unwrap();
        assert!(pb.archivos_tocados.is_empty());
        assert_eq!(pb.changeset_limpio, Some(32));
    }

    #[test]
    fn alerta_rama_ajena_ignora_meta_y_no_deshace_cambios() {
        let mut ajena = Tarea::nueva("T-101", "Ajena", TipoTarea::Scripting, ADMIN, HOY);
        ajena.asignado_a = Some(LIDER.into());
        ajena.estado = EstadoTarea::EnProduccion;
        ajena.rama_asociada = Some("/main/dev/T-101-ajena".into());

        let mut propia = Tarea::nueva("T-102", "Mia", TipoTarea::Scripting, ADMIN, HOY);
        propia.asignado_a = Some(DEV.into());
        propia.estado = EstadoTarea::EnProduccion;
        propia.rama_asociada = Some("/main/dev/T-102-mia".into());

        let mut terminada = Tarea::nueva("T-103", "Cerrada", TipoTarea::Scripting, ADMIN, HOY);
        terminada.asignado_a = Some(DEV.into());
        terminada.estado = EstadoTarea::Terminada;
        terminada.rama_asociada = Some("/main/dev/T-103-cerrada".into());

        let todas = vec![ajena, propia, terminada];

        // Solo `.meta` o rama propia asignada NO disparan alerta.
        assert!(evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-101-ajena",
            &["Assets/Player.cs.meta".into()],
            &[]
        )
        .is_none());
        assert!(evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-102-mia",
            &["Assets/Player.cs".into()],
            &[]
        )
        .is_none());

        // En la rama de una tarea propia ya terminada: avisa que está terminada, no que es ajena.
        let en_terminada = evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-103-cerrada",
            &["Assets/Player.cs".into()],
            &[],
        )
        .unwrap();
        assert!(
            en_terminada
                .mensaje
                .contains("T-103, que ya está terminada"),
            "{}",
            en_terminada.mensaje
        );
        let ajena_msg = evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-101-ajena",
            &["Assets/Player.cs".into()],
            &[],
        )
        .unwrap();
        assert!(ajena_msg.mensaje.contains("T-101, que no te pertenece"));

        // En `dev` con cambio real sí alerta y sugiere la rama asignada.
        let en_dev = evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev",
            &["Assets/Enemy.cs".into(), "Assets/Enemy.cs.meta".into()],
            &[],
        )
        .expect("debe alertar en /main/dev");
        assert_eq!(en_dev.tarea_ajena_id, None);
        assert_eq!(en_dev.rama_sugerida.as_deref(), Some("/main/dev/T-102-mia"));
        assert_eq!(en_dev.archivos, vec!["Assets/Enemy.cs".to_string()]);
        assert!(en_dev.mensaje.contains("/main/dev/T-102-mia"));

        // En rama ajena o terminada con check-in reciente propio sí alerta e identifica tarea/dueño.
        let en_ajena = evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-101-ajena",
            &[],
            &["Assets/UI.png".into()],
        )
        .expect("debe alertar en rama ajena");
        assert_eq!(en_ajena.tarea_ajena_id.as_deref(), Some("T-101"));
        assert_eq!(en_ajena.dueno_rama.as_deref(), Some(LIDER));
        assert!(en_ajena.mensaje.contains("T-101"));

        let en_cerrada = evaluar_alerta_rama_ajena(
            &todas,
            DEV,
            "/main/dev/T-103-cerrada",
            &["Assets/Fix.cs".into()],
            &[],
        )
        .expect("rama terminada ya no debe editarse");
        assert_eq!(en_cerrada.tarea_ajena_id.as_deref(), Some("T-103"));
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_hacer_checkin() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{
            asignar_en, cambiar_a_rama_tarea_en, cambios_pendientes_en, hacer_checkin_en, tomar_en,
        };

        correr_entorno_real("105", |env| {
            env.crear_usuario(DEV, Rol::Desarrollador);
            let admin_email = env.admin_fila.email.clone();

            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 105",
                &["Sub checkin 105"],
            );
            let sub_id = grupo[1].id.clone();
            let indep = env.crear_tarea(&admin_email, Rol::Administrador, "Otra rama 105");
            let asg_indep = asignar_en(&env.estado_a, &indep.id, &admin_email).unwrap();
            env.registrar_ramas_de(&asg_indep);

            let tomadas = tomar_en(&env.estado_a, &sub_id).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_sub = tomadas[1].rama_asociada.clone().unwrap();

            // Guardia: otro usuario o rama padre con subtareas rechazan `hacer_checkin_en`.
            env.estado_a.fijar_usuario(Some(DEV));
            assert!(hacer_checkin_en(
                &env.estado_a,
                &rama_sub,
                "No soy dueño",
                "",
                TipoTarea::Scripting
            )
            .is_err());
            env.estado_a.fijar_usuario(Some(&admin_email));
            assert!(hacer_checkin_en(
                &env.estado_a,
                &rama_padre,
                "Padre",
                "",
                TipoTarea::Scripting
            )
            .is_err());

            // Guardia de rama incorrecta: al volver a /main/dev, detecta rama incorrecta y bloquea check-in.
            env.volver_a_dev();
            let pend_fuera = cambios_pendientes_en(&env.estado_a, Some(&rama_sub)).unwrap();
            assert_eq!(pend_fuera.rama_actual, "/main/dev");
            assert!(!pend_fuera.en_rama_esperada);
            assert!(pend_fuera.archivos.is_empty());
            let err_rama =
                hacer_checkin_en(&env.estado_a, &rama_sub, "En dev", "", TipoTarea::Scripting)
                    .unwrap_err();
            assert!(err_rama.to_string().contains("cambia de rama"));

            // Ofrecer cambiar de rama: `cambiar_a_rama_tarea_en` devuelve el workspace a `rama_sub`.
            let cambiada = cambiar_a_rama_tarea_en(&env.estado_a, &sub_id).unwrap();
            assert_eq!(cambiada, rama_sub);

            // Sin cambios pendientes rechaza `hacer_checkin_en`; agregando un archivo, `cm status` lo lista.
            assert!(
                hacer_checkin_en(&env.estado_a, &rama_sub, "Vacio", "", TipoTarea::Scripting)
                    .is_err()
            );
            let archivo = env.ws_ruta.join("script-105.txt");
            std::fs::write(&archivo, "contenido 105").unwrap();
            Comando::cm()
                .arg("add")
                .arg(archivo.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            let pend = cambios_pendientes_en(&env.estado_a, Some(&rama_sub)).unwrap();
            assert!(pend.en_rama_esperada);
            assert_eq!(pend.rama_actual, rama_sub);
            assert!(pend.archivos.iter().any(|a| a.contains("script-105.txt")));
            assert!(cambiar_a_rama_tarea_en(&env.estado_a, &indep.id).is_err());

            // Check-in real desde BranchBoard con título, descripción y tipo `Audio`.
            let commit = hacer_checkin_en(
                &env.estado_a,
                &rama_sub,
                "Sistema de audio 105",
                "Efectos base de combate",
                TipoTarea::Audio,
            )
            .unwrap();
            let cs: i64 = commit.hash.parse().unwrap();
            assert!(cs > 0);
            assert_eq!(commit.mensaje, "Sistema de audio 105");
            assert_eq!(
                commit.descripcion.as_deref(),
                Some("Efectos base de combate")
            );
            assert_eq!(commit.tipo, Some(TipoTarea::Audio));

            let pend_despues = cambios_pendientes_en(&env.estado_a, Some(&rama_sub)).unwrap();
            assert!(pend_despues.archivos.is_empty());

            // Releer con `revisar_actualizaciones_en` conserva `tipo` y no marca `modificada`.
            let pol = revisar_actualizaciones_en(&env.estado_a, Some(&sub_id)).unwrap();
            assert!(pol.tareas_modificadas.is_empty());
            let cs_a = env
                .estado_a
                .con_db(|db| commits::de_tarea(db.conexion(), &sub_id))
                .unwrap();
            assert_eq!(cs_a.len(), 1);
            assert_eq!(cs_a[0].tipo, Some(TipoTarea::Audio));

            // Máquina B sincroniza vía OneDrive el Commit con su `tipo` y `ultimo_changeset_visto`.
            env.sincronizar_b();
            let cs_b = commits::de_tarea(env.db_b.conexion(), &sub_id).unwrap();
            assert_eq!(cs_b.len(), 1);
            assert_eq!(cs_b[0].hash, commit.hash);
            assert_eq!(cs_b[0].tipo, Some(TipoTarea::Audio));
            assert_eq!(
                cs_b[0].descripcion.as_deref(),
                Some("Efectos base de combate")
            );
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &sub_id)
                    .unwrap()
                    .ultimo_changeset_visto,
                Some(cs)
            );
        });
    }

    #[test]
    fn en_espera_bloquea_revision_y_se_convierte_en_subtarea() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let autor_lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };

        crear_con_subtareas(
            c,
            &autor_lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Padre 106".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![DatosSubtareaNueva {
                    tipo: TipoTarea::Scripting,
                    titulo: "Sub normal".into(),
                    detalles: String::new(),
                }],
            },
            AHORA,
            HOY,
        )
        .unwrap();
        tomar(
            c,
            &autor_lider,
            "T-101-1",
            |_| {
                Ok(vec![
                    (
                        "T-101".into(),
                        Rama {
                            id: 1,
                            name: "/main/dev/T-101-padre-106".into(),
                            head_changeset: 10,
                        },
                    ),
                    (
                        "T-101-1".into(),
                        Rama {
                            id: 2,
                            name: "/main/dev/T-101-padre-106/T-101-1-sub-normal".into(),
                            head_changeset: 11,
                        },
                    ),
                ])
            },
            "2026-11-15T15:01:00Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &autor_lider,
            "T-101-1",
            EstadoTarea::EnRevision,
            "2026-11-15T15:02:00Z",
        )
        .unwrap();

        // Crear subtarea "En espera" en T-101: bloquea EnRevision en padre y en sí misma.
        let esp =
            crear_en_espera(c, &autor_lider, "T-101", 2, "2026-11-15T15:03:00Z", HOY).unwrap();
        assert_eq!(esp.tipo, TipoTarea::SinDefinir);
        assert_eq!(esp.estado, EstadoTarea::EnProduccion);
        assert_eq!(
            db_tareas::obtener(c, "T-101").unwrap().estado,
            EstadoTarea::EnProduccion
        );
        assert!(cambiar_estado(
            c,
            &autor_lider,
            "T-101",
            EstadoTarea::EnRevision,
            "2026-11-15T15:04:00Z"
        )
        .is_err());
        assert!(cambiar_estado(
            c,
            &autor_lider,
            &esp.id,
            EstadoTarea::EnRevision,
            "2026-11-15T15:04:00Z"
        )
        .is_err());

        // Convertir "En espera" en subtarea con rama propia.
        let conv = convertir_espera_en_subtarea(
            c,
            &autor_lider,
            &DatosRamaDesdeEspera {
                espera_id: &esp.id,
                titulo: "Fix colision",
                detalles: "Ajuste pendiente",
                tipo: TipoTarea::Scripting,
                asignado_a: LIDER,
                rama: "/main/dev/T-101-padre-106/T-101-2-fix-colision",
                ultimo_changeset_visto: 10,
            },
            "2026-11-15T15:05:00Z",
        )
        .unwrap();
        assert_eq!(conv.tipo, TipoTarea::Scripting);
        assert_eq!(conv.estado, EstadoTarea::EnProduccion);
        assert_eq!(
            conv.rama_asociada.as_deref(),
            Some("/main/dev/T-101-padre-106/T-101-2-fix-colision")
        );

        // Segunda En espera -> quitar_en_espera la elimina limpiamente.
        let esp2 =
            crear_en_espera(c, &autor_lider, "T-101", 1, "2026-11-15T15:06:00Z", HOY).unwrap();
        quitar_en_espera(c, &autor_lider, &esp2.id, "2026-11-15T15:07:00Z").unwrap();
        assert!(db_tareas::buscar(c, &esp2.id).unwrap().is_none());

        // Máquina B sincroniza vía ops/ y llega al mismo estado.
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        let conv_b = db_tareas::obtener(e.db_b.conexion(), &conv.id).unwrap();
        assert_eq!(conv_b.tipo, TipoTarea::Scripting);
        assert_eq!(conv_b.titulo, "Fix colision");
        assert!(db_tareas::buscar(e.db_b.conexion(), &esp2.id)
            .unwrap()
            .is_none());
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_subtarea_en_espera() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{
            cambiar_estado_en, cambios_pendientes_en, crear_rama_desde_espera_en, hacer_checkin_en,
            tomar_en,
        };
        use crate::ramas;

        correr_entorno_real("106", |env| {
            let admin_email = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 106",
                &["Sub normal 106"],
            );
            let padre_id = grupo[0].id.clone();
            let sub_id = grupo[1].id.clone();

            let tomadas = tomar_en(&env.estado_a, &sub_id).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();

            // Terminamos la subtarea normal para demostrar que solo "En espera" bloquea al padre.
            env.volver_a_dev();
            cambiar_estado_en(&env.estado_a, &sub_id, EstadoTarea::EnProduccion).unwrap();
            cambiar_estado_en(&env.estado_a, &sub_id, EstadoTarea::EnRevision).unwrap();
            cambiar_estado_en(&env.estado_a, &sub_id, EstadoTarea::Terminada).unwrap();

            // 1) Trabajo sin check-in directo en la rama padre -> polling crea "En espera".
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            let archivo = env.ws_ruta.join("directo-en-padre-106.txt");
            std::fs::write(&archivo, "cambio directo 106").unwrap();
            Comando::cm()
                .arg("add")
                .arg(archivo.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            let pol1 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            let espera_id = pol1.espera_creada.expect("debe crear subtarea En espera");
            let esp_a = env
                .estado_a
                .con_db(|db| db_tareas::obtener(db.conexion(), &espera_id))
                .unwrap();
            assert_eq!(esp_a.tipo, TipoTarea::SinDefinir);
            assert_eq!(esp_a.titulo, "En espera");
            assert_eq!(esp_a.estado, EstadoTarea::EnProduccion);

            // Bloqueos: en padre no se hace check-in ni pasa a revisión mientras exista En espera.
            assert!(hacer_checkin_en(
                &env.estado_a,
                &rama_padre,
                "Prohibido",
                "",
                TipoTarea::Scripting
            )
            .is_err());
            assert!(cambiar_estado_en(&env.estado_a, &padre_id, EstadoTarea::EnRevision).is_err());
            assert!(cambiar_estado_en(&env.estado_a, &espera_id, EstadoTarea::EnRevision).is_err());

            env.sincronizar_b();
            let esp_b = db_tareas::obtener(env.db_b.conexion(), &espera_id).unwrap();
            assert_eq!(esp_b.tipo, TipoTarea::SinDefinir);

            // 2) Crear rama desde En espera: crea rama hija y lleva el cambio pendiente con `--noinput`.
            let convertida = crear_rama_desde_espera_en(
                &env.estado_a,
                &espera_id,
                "Nueva sub UI 106",
                "Movida desde rama padre",
                TipoTarea::UiInterfaz,
            )
            .unwrap();
            let rama_nueva = convertida.rama_asociada.clone().unwrap();
            env.registrar_rama(&rama_nueva);
            assert_eq!(convertida.tipo, TipoTarea::UiInterfaz);
            assert_eq!(convertida.estado, EstadoTarea::EnProduccion);

            let pend_hija = cambios_pendientes_en(&env.estado_a, Some(&rama_nueva)).unwrap();
            assert!(pend_hija.en_rama_esperada);
            assert!(
                pend_hija
                    .archivos
                    .iter()
                    .any(|a| a.contains("directo-en-padre-106.txt")),
                "archivos pendientes en la hija: {:?}",
                pend_hija.archivos
            );

            // Check-in real en la nueva hija + sync en B.
            hacer_checkin_en(
                &env.estado_a,
                &rama_nueva,
                "Commit movido desde espera",
                "Guardado en su rama",
                TipoTarea::UiInterfaz,
            )
            .unwrap();
            env.sincronizar_b();
            let conv_b = db_tareas::obtener(env.db_b.conexion(), &espera_id).unwrap();
            assert_eq!(conv_b.tipo, TipoTarea::UiInterfaz);
            assert_eq!(conv_b.rama_asociada.as_deref(), Some(rama_nueva.as_str()));

            // 3) Guardia de rama al crear desde espera + retiro automático si la rama padre queda limpia.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            let tmp_arch = env.ws_ruta.join("temporal-106.txt");
            std::fs::write(&tmp_arch, "temp").unwrap();
            Comando::cm()
                .arg("add")
                .arg(tmp_arch.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            let pol2 = revisar_actualizaciones_en(&env.estado_a, Some(&padre_id)).unwrap();
            let esp2_id = pol2.espera_creada.expect("debe crear segunda En espera");
            ramas::descartar_cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();
            env.volver_a_dev();
            assert!(crear_rama_desde_espera_en(
                &env.estado_a,
                &esp2_id,
                "Desde dev bloqueado",
                "",
                TipoTarea::Audio
            )
            .is_err());

            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            let pol3 = revisar_actualizaciones_en(&env.estado_a, Some(&padre_id)).unwrap();
            assert_eq!(pol3.espera_quitada.as_deref(), Some(esp2_id.as_str()));
            env.sincronizar_b();
            assert!(db_tareas::buscar(env.db_b.conexion(), &esp2_id)
                .unwrap()
                .is_none());
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_subtarea_con_cambios() {
        use crate::comandos::tareas::{
            cambios_pendientes_en, crear_subtarea_con_cambios_en, tomar_en,
        };

        correr_entorno_real("315b", |env| {
            let admin_email = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "General 315b",
                &["Etapa 315b"],
            );
            let etapa = grupo[1].id.clone();
            let tomadas = tomar_en(&env.estado_a, &etapa).unwrap();
            env.registrar_ramas_de(&tomadas);
            let hijas = |env: &EntornoRealPrueba| {
                env.estado_a
                    .con_db(|db| db_tareas::hijas(db.conexion(), &etapa))
                    .unwrap()
            };
            let crear = |env: &EntornoRealPrueba, titulo: &str| {
                crear_subtarea_con_cambios_en(
                    &env.estado_a,
                    &etapa,
                    titulo,
                    "Que mire al jugador",
                    TipoTarea::Scripting,
                )
            };

            // Sin cambios no crea nada.
            assert!(crear(env, "Luz 315b").is_err());
            assert!(hijas(env).is_empty());

            // Un archivo nuevo, uno modificado, uno movido y uno borrado, sin enviar.
            let nuevo = env.ws_ruta.join("luz-315b.txt");
            std::fs::write(&nuevo, "luz").unwrap();
            let leeme = env.ws_ruta.join("LEEME.txt");
            std::fs::write(&leeme, "cambiado 315b").unwrap();
            for args in [
                &["move", "T-104.txt", "movido-315b.txt"][..],
                &["remove", "directo_en_dev.txt"][..],
            ] {
                crate::cm::Comando::cm()
                    .args(args.iter().copied())
                    .en(&env.ws_ruta)
                    .exigir_exito(&env.estado_a)
                    .unwrap();
            }
            crate::cm::Comando::cm()
                .arg("add")
                .arg(nuevo.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            // Si falla al crear la rama (ya existe una igual), los cambios siguen y no queda "En espera".
            let rama_etapa = tomadas
                .iter()
                .find(|t| t.id == etapa)
                .and_then(|t| t.rama_asociada.clone())
                .unwrap();
            let ocupada = format!("{rama_etapa}/{etapa}-1-ocupada-315b");
            crate::cm::Comando::cm()
                .args(["branch", "create"])
                .arg(format!("br:{ocupada}@{}", env.repo_cm))
                .exigir_exito(&env.estado_a)
                .unwrap();
            env.registrar_rama(&ocupada);
            let fallo = crear(env, "Ocupada 315b").unwrap_err().to_string();
            assert!(fallo.contains("ya existe"), "{fallo}");
            assert!(hijas(env).is_empty());
            let en_padre = cambios_pendientes_en(&env.estado_a, Some(&rama_etapa)).unwrap();
            assert!(en_padre.en_rama_esperada);
            assert_eq!(en_padre.archivos.len(), 4);

            let (sub, movidos) = crear(env, "Luz 315b").unwrap();
            let rama = sub.rama_asociada.clone().unwrap();
            env.registrar_rama(&rama);
            assert_eq!(movidos.len(), 4);
            assert_eq!(sub.tarea_padre_id.as_deref(), Some(etapa.as_str()));
            assert_eq!(sub.titulo, "Luz 315b");
            assert_eq!(sub.estado, EstadoTarea::EnProduccion);
            assert_eq!(hijas(env).len(), 1, "sin provisionales");
            let en_hija = cambios_pendientes_en(&env.estado_a, Some(&rama)).unwrap();
            assert!(en_hija.en_rama_esperada);
            assert_eq!(en_hija.archivos.len(), 4, "{:?}", en_hija.archivos);
            assert_eq!(std::fs::read_to_string(&nuevo).unwrap(), "luz");
            assert_eq!(std::fs::read_to_string(&leeme).unwrap(), "cambiado 315b");
            assert!(env.ws_ruta.join("movido-315b.txt").exists());
            assert!(!env.ws_ruta.join("directo_en_dev.txt").exists());

            // Con la carpeta ya en la hija, no mueve nada del padre.
            assert!(crear(env, "Otra 315b").is_err());

            env.sincronizar_b();
            let en_b = db_tareas::obtener(env.db_b.conexion(), &sub.id).unwrap();
            assert_eq!(en_b.rama_asociada.as_deref(), Some(rama.as_str()));
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_mcp_trabaja_una_tarea() {
        use crate::mcp::herramientas::usar;
        use serde_json::{json, Value};

        correr_entorno_real("mcp", |env| {
            let admin = env.admin_fila.email.clone();
            let id = env.crear_tarea(&admin, Rol::Administrador, "Ciclo MCP").id;
            let pedir =
                |env: &EntornoRealPrueba, h: &str, args: Value| usar(&env.estado_a, h, args);
            let bien = |env: &EntornoRealPrueba, h: &str, args: Value| {
                pedir(env, h, args).unwrap_or_else(|e| panic!("{h}: {e}"))
            };
            let tomada = bien(env, "tomar_tarea", json!({ "id": id, "agente": "Claude" }));
            let rama = tomada["rama"].as_str().unwrap().to_string();
            env.registrar_rama(&rama);
            let leeme = env.ws_ruta.join("LEEME.txt");
            let original = std::fs::read_to_string(&leeme).unwrap();

            let otra = env.crear_tarea(&admin, Rol::Administrador, "Otra MCP").id;
            std::fs::write(&leeme, format!("{original}\nlínea del agente\n")).unwrap();
            std::fs::create_dir_all(env.ws_ruta.join("IA MCP")).unwrap();
            for (r, texto) in [
                ("IA MCP.meta", "guid: 1"),
                ("IA MCP/Año.cs", "class A {}\n"),
                ("IA MCP/Año.cs.meta", "guid: 2"),
                ("suelto-mcp.txt", "no va"),
            ] {
                std::fs::write(env.ws_ruta.join(r), texto).unwrap();
            }
            let v = bien(
                env,
                "cambios_sin_enviar",
                json!({ "rutas": ["LEEME.txt", "IA MCP/Año.cs"] }),
            );
            assert_eq!(v["tarea"], id.as_str());
            assert_eq!(v["cambiados"].as_array().unwrap().len(), 1, "{v}");
            let nuevos = v["nuevos_sin_agregar"].to_string();
            assert!(
                nuevos.contains("IA MCP/Año.cs\"") && nuevos.contains("suelto-mcp"),
                "{v}"
            );
            let texto = v["comparados"][0]["diferencias"].as_str().unwrap();
            assert!(texto.contains("+línea del agente"), "{v}");
            assert!(v["comparados"][1]["diferencias"]
                .as_str()
                .unwrap()
                .contains("+class A {}"));
            assert!(pedir(
                env,
                "cambios_sin_enviar",
                json!({ "rutas": ["../fuera.txt"] })
            )
            .is_err());

            // Con cambios sin enviar no toma otra.
            assert!(pedir(env, "tomar_tarea", json!({ "id": otra })).is_err());

            // Sin nombrar todo lo cambiado no envía, y con cambios sin enviar no va a revisión.
            let envio = |archivos: Value| json!({ "id": id, "titulo": "Ciclo", "archivos": archivos, "agente": "Claude" });
            assert!(pedir(env, "enviar_cambios", envio(json!(["IA MCP/Año.cs"]))).is_err());
            assert!(pedir(env, "enviar_a_revision", json!({ "id": id })).is_err());
            let v = bien(
                env,
                "enviar_cambios",
                envio(json!(["LEEME.txt", "IA MCP/Año.cs"])),
            );
            assert_eq!(v["agregados"].as_array().unwrap().len(), 4, "{v}");
            let v = bien(env, "cambios_sin_enviar", json!({}));
            assert_eq!(v["cambiados"], json!([]));
            assert_eq!(v["nuevos_sin_agregar"], json!(["suelto-mcp.txt"]));

            let v = bien(env, "cambios_de_rama", json!({ "id": id, "filtro": ".cs" }));
            let ruta = v["archivos"][0]["ruta"].clone();
            assert_eq!(
                (&v["total"], &v["meta_ocultos"]),
                (&json!(1), &json!(1)),
                "{v}"
            );
            let v = bien(
                env,
                "cambios_de_archivo",
                json!({ "id": id, "rutas": [ruta, "/LEEME.txt"] }),
            );
            assert_eq!(v["archivos"].as_array().unwrap().len(), 2);
            assert!(v["archivos"][1]["diferencias"]
                .as_str()
                .unwrap()
                .contains("+línea del agente"));

            bien(
                env,
                "enviar_a_revision",
                json!({ "id": id, "agente": "Claude" }),
            );
            let t = bien(env, "ver_tarea", json!({ "id": id }));
            assert_eq!(t["estado"], "en revisión");
            assert!(t["checkins"][0]["descripcion"]
                .as_str()
                .unwrap()
                .contains("Enviado por Claude (IA)"));

            // Tiene un envío: eliminarla pide confirmar; restaurarla la deja como estaba.
            assert!(pedir(
                env,
                "eliminar_tarea",
                json!({ "ids": [id], "motivo": "Prueba" })
            )
            .is_err());
            let confirmar =
                json!({ "ids": [id], "motivo": "Prueba", "confirmar": true, "agente": "Claude" });
            bien(env, "eliminar_tarea", confirmar);
            env.sincronizar_b();
            assert!(
                db_tareas::obtener(env.db_b.conexion(), &id)
                    .unwrap()
                    .eliminada
            );
            bien(
                env,
                "restaurar_tarea",
                json!({ "id": id, "agente": "Claude" }),
            );
            env.sincronizar_b();
            let b = db_tareas::obtener(env.db_b.conexion(), &id).unwrap();
            assert!(!b.eliminada && b.estado == EstadoTarea::EnRevision);
            assert_eq!(b.rama_asociada.as_deref(), Some(rama.as_str()));
            let comentarios = crate::comentarios::de_tarea(env.db_b.conexion(), &id).unwrap();
            assert_eq!(comentarios.len(), 5);
            assert!(comentarios
                .iter()
                .all(|c| c.ia.as_deref() == Some("Claude")));
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_tarea_vacia_no_va_a_revision() {
        use crate::cm::Comando;
        use crate::comandos::tareas::tomar_en;
        use crate::revision::exigir_lista_para_revision;

        correr_entorno_real("vacia", |env| {
            let admin = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin,
                Rol::Administrador,
                "Padre vacía",
                &["Sub A vacía", "Sub B vacía"],
            );
            let (padre, a, b) = (&grupo[0].id, &grupo[1].id, &grupo[2].id);
            let motivo = |env: &EntornoRealPrueba, id: &str| {
                exigir_lista_para_revision(&env.estado_a, id)
                    .unwrap_err()
                    .to_string()
            };
            let unir = |env: &EntornoRealPrueba, de: &str, a: &str| {
                Comando::cm()
                    .args(["merge", &format!("br:{de}@{}", env.repo_cm)])
                    .arg(format!("--to=br:{a}@{}", env.repo_cm))
                    .args(["--merge", "-c=Unión de prueba"])
                    .exigir_exito(&env.estado_a)
                    .unwrap();
            };

            let tomadas = tomar_en(&env.estado_a, b).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_b = tomadas[1].rama_asociada.clone().unwrap();
            let tomadas = tomar_en(&env.estado_a, a).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_a = tomadas
                .iter()
                .find(|t| &t.id == a)
                .and_then(|t| t.rama_asociada.clone())
                .unwrap();

            // Vacía, también por el MCP; con cambios locales, dice que los envíe.
            assert!(motivo(env, a).contains("está vacía"), "{}", motivo(env, a));
            // El MCP solo manda las que están en producción: recién tomada está "por hacer".
            crate::comandos::tareas::cambiar_estado_en(
                &env.estado_a,
                a,
                EstadoTarea::EnProduccion,
            )
            .unwrap();
            let por_mcp = crate::mcp::herramientas::usar(
                &env.estado_a,
                "enviar_a_revision",
                serde_json::json!({ "id": a }),
            )
            .unwrap_err()
            .to_string();
            assert!(por_mcp.contains("está vacía"), "{por_mcp}");
            let leeme = env.ws_ruta.join("LEEME.txt");
            let original = std::fs::read(&leeme).unwrap();
            std::fs::write(&leeme, "sin enviar").unwrap();
            assert!(
                motivo(env, a).contains("usa Enviar cambios"),
                "{}",
                motivo(env, a)
            );
            std::fs::write(&leeme, original).unwrap();

            // Con un envío propio ya puede ir; su tarea general sigue vacía hasta unirla.
            env.commit_real("vacia_a.txt", "a", "Envío A");
            exigir_lista_para_revision(&env.estado_a, a).unwrap();
            assert!(motivo(env, padre).contains("está vacía"));
            unir(env, &rama_a, &rama_padre);
            exigir_lista_para_revision(&env.estado_a, padre).unwrap();

            // Traer lo de la tarea general no llena la otra subtarea.
            unir(env, &rama_padre, &rama_b);
            assert!(motivo(env, b).contains("está vacía"), "{}", motivo(env, b));
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_guardar_y_recuperar_cambios() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::comandos::tareas::{hacer_checkin_en, tomar_en};
        use crate::guardados::{cuantos, descartar_en, guardar_en, listar_en, recuperar_en};

        correr_entorno_real("guardar", |env| {
            let admin = env.admin_fila.email.clone();
            let id = env.crear_tarea(&admin, Rol::Administrador, "Guardar 1").id;
            let tomada = tomar_en(&env.estado_a, &id).unwrap();
            env.registrar_ramas_de(&tomada);
            let rama = tomada[0].rama_asociada.clone().unwrap();
            let ruta = |r: &str| env.ws_ruta.join(r);
            let leer = |r: &str| std::fs::read_to_string(ruta(r)).unwrap();
            let cm = |args: &[&str]| {
                crate::cm::Comando::cm()
                    .args(args.iter().copied())
                    .en(&env.ws_ruta)
                    .exigir_exito(&env.estado_a)
                    .unwrap()
            };
            let pendientes =
                || crate::ramas::cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();
            let original = leer("LEEME.txt");

            // Lo que dejó una corrida anterior que falló a la mitad.
            for g in listar_en(&env.estado_a).unwrap() {
                descartar_en(&env.estado_a, &g.tarea_id, g.shelve).unwrap();
            }
            // Solo otra fecha: no hay nada que guardar.
            std::fs::write(ruta("LEEME.txt"), &original).unwrap();
            assert!(guardar_en(&env.estado_a, &id).is_err(), "sin cambios");

            // Nuevo en carpeta nueva, modificado, movido y borrado; un privado que no se toca.
            std::fs::create_dir_all(ruta("nueva")).unwrap();
            std::fs::write(ruta("nueva/n.txt"), "nuevo").unwrap();
            cm(&["add", "-R", "nueva"]);
            std::fs::write(ruta("LEEME.txt"), "mio").unwrap();
            cm(&["move", "T-104.txt", "movido.txt"]);
            cm(&["remove", "directo_en_dev.txt"]);
            std::fs::write(ruta("privado.txt"), "p").unwrap();
            let sin_enviar = pendientes();

            let g = guardar_en(&env.estado_a, &id).unwrap();
            assert!(pendientes().is_empty());
            assert_eq!(leer("LEEME.txt"), original);
            assert!(!ruta("nueva").exists() && ruta("T-104.txt").exists());
            assert_eq!(leer("privado.txt"), "p");
            assert_eq!(cuantos(&env.estado_a, &id).unwrap(), 1);
            let lista = listar_en(&env.estado_a).unwrap();
            let mio = lista.iter().find(|x| x.shelve == g.shelve).unwrap();
            assert_eq!(mio.archivos.len(), sin_enviar.len(), "{:?}", mio.archivos);
            assert!(recuperar_en(&env.estado_a, "T-999", g.shelve).is_err());

            // Con otros cambios sin enviar no se mezcla nada.
            std::fs::write(ruta("LEEME.txt"), "otro").unwrap();
            let e = recuperar_en(&env.estado_a, &id, g.shelve).unwrap_err();
            assert_eq!(e.codigo(), "cambios_sin_enviar");
            assert_eq!(leer("LEEME.txt"), "otro");
            cm(&["undo", "LEEME.txt"]);

            // Desde otra rama: vuelve a la suya, los pone todos y borra el guardado.
            env.volver_a_dev();
            recuperar_en(&env.estado_a, &id, g.shelve).unwrap();
            assert_eq!(
                rama_actual_workspace(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .rama,
                rama
            );
            assert_eq!(leer("LEEME.txt"), "mio");
            assert_eq!(leer("nueva/n.txt"), "nuevo");
            assert!(ruta("movido.txt").exists() && !ruta("directo_en_dev.txt").exists());
            assert_eq!(pendientes().len(), sin_enviar.len());
            assert_eq!(cuantos(&env.estado_a, &id).unwrap(), 0);

            // Recuperados se pueden volver a guardar. Si la rama cambió uno de ellos, no se pisa.
            // (`cm` da por «sin cambios» un archivo recuperado: tiene que quedar dentro igual.)
            let g = guardar_en(&env.estado_a, &id).unwrap();
            assert!(
                g.archivos.contains(&"LEEME.txt".to_string()),
                "{:?}",
                g.archivos
            );
            assert_eq!(g.archivos.len(), sin_enviar.len());
            assert!(!ruta("nueva").exists());
            std::fs::write(ruta("LEEME.txt"), "enviado").unwrap();
            hacer_checkin_en(&env.estado_a, &rama, "c1", "", TipoTarea::Scripting).unwrap();
            let e = recuperar_en(&env.estado_a, &id, g.shelve)
                .unwrap_err()
                .to_string();
            assert!(e.contains("LEEME.txt") && !e.contains("nueva"), "{e}");
            assert!(pendientes().is_empty());
            assert_eq!(cuantos(&env.estado_a, &id).unwrap(), 1);

            descartar_en(&env.estado_a, &id, g.shelve).unwrap();
            assert_eq!(cuantos(&env.estado_a, &id).unwrap(), 0);
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_llevar_cambios_a_otra_tarea() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::comandos::tareas::{
            cambiar_a_rama_tarea_en, hacer_checkin_en, llevar_cambios_a_tarea_en, tomar_en,
            tomar_llevando_en,
        };

        correr_entorno_real("llevar", |env| {
            let admin = env.admin_fila.email.clone();
            let [a, b, c] = ["Llevar A", "Llevar B", "Llevar C"]
                .map(|t| env.crear_tarea(&admin, Rol::Administrador, t).id);
            let leeme = env.ws_ruta.join("LEEME.txt");
            let leer = || std::fs::read_to_string(&leeme).unwrap();
            let tomada = tomar_en(&env.estado_a, &b).unwrap();
            env.registrar_ramas_de(&tomada);
            let rama_b = tomada[0].rama_asociada.clone().unwrap();
            // B avanza: su cabeza ya no es el punto del que nace A.
            std::fs::write(env.ws_ruta.join("T-104.txt"), "de B").unwrap();
            hacer_checkin_en(&env.estado_a, &rama_b, "b1", "", TipoTarea::Scripting).unwrap();
            env.volver_a_dev();
            let tomada = tomar_en(&env.estado_a, &a).unwrap();
            env.registrar_ramas_de(&tomada);
            let rama_a = tomada[0].rama_asociada.clone().unwrap();
            let rama = |env: &EntornoRealPrueba| {
                rama_actual_workspace(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .rama
            };

            // Con cambios, cambiar o tomar avisa con su propio código y no mueve nada.
            std::fs::write(&leeme, "mio").unwrap();
            let e = cambiar_a_rama_tarea_en(&env.estado_a, &b).unwrap_err();
            assert_eq!(e.codigo(), "cambios_sin_enviar");
            let e = tomar_en(&env.estado_a, &c).unwrap_err();
            assert_eq!(e.codigo(), "cambios_sin_enviar");

            // Si un archivo es distinto en la otra rama, no se toca nada.
            std::fs::write(env.ws_ruta.join("T-104.txt"), "de A").unwrap();
            let e = llevar_cambios_a_tarea_en(&env.estado_a, &b)
                .unwrap_err()
                .to_string();
            assert!(e.contains("T-104.txt") && !e.contains("LEEME"), "{e}");
            assert_eq!(rama(env), rama_a);
            assert_eq!(leer(), "mio");
            crate::cm::Comando::cm()
                .args(["undo", "T-104.txt"])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            // Sin choques llegan a B, que está en otro punto, sin dejar un shelve, y se pueden enviar.
            let shelves = || {
                crate::cm::Comando::cm()
                    .args(["find", "shelve", "where owner='me'"])
                    .args(["--format={shelveid}", "--nototal"])
                    .en(&env.ws_ruta)
                    .exigir_exito(&env.estado_a)
                    .unwrap()
            };
            let antes = shelves();
            llevar_cambios_a_tarea_en(&env.estado_a, &b).unwrap();
            assert_eq!(shelves(), antes);
            assert_eq!(rama(env), rama_b);
            assert_eq!(leer(), "mio");
            assert_eq!(
                crate::ramas::cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap(),
                ["LEEME.txt"]
            );
            hacer_checkin_en(&env.estado_a, &rama_b, "b2", "", TipoTarea::Scripting).unwrap();

            // Tomar una tarea sin rama llevándose los cambios.
            env.volver_a_dev();
            std::fs::write(&leeme, "para C").unwrap();
            let tomada = tomar_llevando_en(&env.estado_a, &c, true).unwrap();
            env.registrar_ramas_de(&tomada);
            assert_eq!(Some(rama(env)), tomada[0].rama_asociada);
            assert_eq!(leer(), "para C");
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_cambios_prestados() {
        use crate::cm::Comando;
        use crate::comandos::tareas::{
            asignar_en, cambiar_estado_en, devolver_cambios_prestados_en, hacer_checkin_en,
            listar_cambios_prestados_en, tomar_en, traer_cambios_en,
        };
        use crate::ramas;

        correr_entorno_real("108", |env| {
            let admin_email = env.admin_fila.email.clone();
            let origen = env.crear_tarea(&admin_email, Rol::Administrador, "Origen prestamo 108");
            let destino = env.crear_tarea(&admin_email, Rol::Administrador, "Destino prestamo 108");

            // Registrar destino después de origen: la limpieza borra primero destino (quita los merge links).
            let asg_origen = asignar_en(&env.estado_a, &origen.id, &admin_email).unwrap();
            env.registrar_ramas_de(&asg_origen);
            let rama_origen = asg_origen[0].rama_asociada.clone().unwrap();

            let tom_destino = tomar_en(&env.estado_a, &destino.id).unwrap();
            env.registrar_ramas_de(&tom_destino);
            let rama_destino = tom_destino[0].rama_asociada.clone().unwrap();

            // Trabajo en origen: dos commits reales en Unity VC.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_origen).unwrap();
            let arch1 = env.ws_ruta.join("prestamo-uno-108.txt");
            std::fs::write(&arch1, "uno 108").unwrap();
            Comando::cm()
                .arg("add")
                .arg(arch1.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let commit1 = hacer_checkin_en(
                &env.estado_a,
                &rama_origen,
                "Primer avance 108",
                "",
                TipoTarea::Scripting,
            )
            .unwrap();

            let arch2 = env.ws_ruta.join("prestamo-dos-108.txt");
            let arch3 = env.ws_ruta.join("prestamo-tres-108.txt");
            std::fs::write(&arch2, "dos 108").unwrap();
            std::fs::write(&arch3, "tres 108").unwrap();
            Comando::cm()
                .arg("add")
                .args([
                    arch2.to_string_lossy().as_ref(),
                    arch3.to_string_lossy().as_ref(),
                ])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            hacer_checkin_en(
                &env.estado_a,
                &rama_origen,
                "Segundo avance 108",
                "",
                TipoTarea::Scripting,
            )
            .unwrap();

            // Trabajo propio en destino + pruebas de guardia de rama y "check-in primero".
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_destino).unwrap();
            let propio = env.ws_ruta.join("propio-108.txt");
            std::fs::write(&propio, "propio 108").unwrap();
            Comando::cm()
                .arg("add")
                .arg(propio.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            hacer_checkin_en(
                &env.estado_a,
                &rama_destino,
                "Propio destino 108",
                "",
                TipoTarea::UiInterfaz,
            )
            .unwrap();

            // El primer check-in ya las pasó solas a 'en producción' (#296), así que el origen se puede traer.
            for id in [&origen.id, &destino.id] {
                let t = env
                    .estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), id))
                    .unwrap();
                assert_eq!(t.estado, EstadoTarea::EnProduccion);
            }

            // Cambio pendiente en EnProduccion debe bloquear traer_cambios hasta hacer check-in o limpiar.
            let sucio = env.ws_ruta.join("sucio-108.txt");
            std::fs::write(&sucio, "sin checkin").unwrap();
            Comando::cm()
                .arg("add")
                .arg(sucio.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let err_sucio =
                traer_cambios_en(&env.estado_a, &destino.id, &origen.id, Some(&commit1.hash))
                    .unwrap_err();
            assert!(err_sucio.to_string().contains("sin enviar"), "{err_sucio}");
            ramas::descartar_cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();
            let _ = std::fs::remove_file(&sucio);

            // Con el workspace fuera de rama_destino, la guardia de rama también bloquea.
            env.volver_a_dev();
            let err_rama =
                traer_cambios_en(&env.estado_a, &destino.id, &origen.id, Some(&commit1.hash))
                    .unwrap_err();
            assert!(
                err_rama.to_string().contains("cambia de rama"),
                "{err_rama}"
            );

            // 1) Préstamo de un commit puntual (`commit1`) en EnProduccion + devolución sustractiva.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_destino).unwrap();
            let p1 = traer_cambios_en(&env.estado_a, &destino.id, &origen.id, Some(&commit1.hash))
                .unwrap();
            assert!(p1.changeset_merge.is_some());
            assert_eq!(p1.hash.as_deref(), Some(commit1.hash.as_str()));
            assert!(p1
                .archivos
                .iter()
                .any(|a| a.contains("prestamo-uno-108.txt")));
            assert!(!p1
                .archivos
                .iter()
                .any(|a| a.contains("prestamo-dos-108.txt")));
            assert!(env.ws_ruta.join("prestamo-uno-108.txt").exists());
            assert!(!env.ws_ruta.join("prestamo-dos-108.txt").exists());
            assert!(
                traer_cambios_en(&env.estado_a, &destino.id, &origen.id, Some(&commit1.hash),)
                    .is_err()
            );
            assert!(cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::Terminada).is_err());

            env.sincronizar_b();
            let p1_b = listar_cambios_prestados_en(&env.estado_a, Some(&destino.id)).unwrap();
            assert_eq!(p1_b.len(), 1);
            assert_eq!(
                db_tareas::obtener(env.db_b.conexion(), &destino.id)
                    .unwrap()
                    .id,
                destino.id
            );
            assert_eq!(
                commits::obtener_prestamo(env.db_b.conexion(), &p1.id).unwrap(),
                p1
            );

            let p1_dev = devolver_cambios_prestados_en(&env.estado_a, &p1.id).unwrap();
            assert!(p1_dev.quitado_en.is_some());
            assert!(p1_dev.quitado_por.is_some());
            assert!(!env.ws_ruta.join("prestamo-uno-108.txt").exists());
            assert!(env.ws_ruta.join("propio-108.txt").exists());
            env.sincronizar_b();
            assert!(commits::obtener_prestamo(env.db_b.conexion(), &p1.id)
                .unwrap()
                .quitado_en
                .is_some());

            // 2) Con destino en EnRevision y origen en Terminada: traer TODOS los cambios (intervalo) y devolver.
            cambiar_estado_en(&env.estado_a, &origen.id, EstadoTarea::EnRevision).unwrap();
            cambiar_estado_en(&env.estado_a, &origen.id, EstadoTarea::Terminada).unwrap();
            cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::EnRevision).unwrap();

            let p2 = traer_cambios_en(&env.estado_a, &destino.id, &origen.id, None).unwrap();
            assert!(p2.hash.is_none());
            assert!(p2.changeset_merge.is_some());
            for nombre in [
                "prestamo-uno-108.txt",
                "prestamo-dos-108.txt",
                "prestamo-tres-108.txt",
            ] {
                assert!(
                    p2.archivos.iter().any(|a| a.contains(nombre)),
                    "falta {nombre} en {:?}",
                    p2.archivos
                );
                assert!(env.ws_ruta.join(nombre).exists(), "debe existir {nombre}");
            }

            // Sigue bloqueando Terminada hasta devolverlo; tras devolver conserva historial y desbloquea.
            assert!(cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::Terminada).is_err());
            let p2_dev = devolver_cambios_prestados_en(&env.estado_a, &p2.id).unwrap();
            assert!(p2_dev.quitado_en.is_some());
            for nombre in [
                "prestamo-uno-108.txt",
                "prestamo-dos-108.txt",
                "prestamo-tres-108.txt",
            ] {
                assert!(
                    !env.ws_ruta.join(nombre).exists(),
                    "debió revertirse {nombre}"
                );
            }
            assert!(env.ws_ruta.join("propio-108.txt").exists());

            cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::Terminada).unwrap();
            env.sincronizar_b();
            let hist_b = commits::prestamos_de_tarea(env.db_b.conexion(), &destino.id).unwrap();
            assert_eq!(hist_b.len(), 2);
            assert!(hist_b.iter().all(|x| x.quitado_en.is_some()));
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_cambios_ajenos_tocados() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{
            asignar_en, cambiar_estado_en, devolver_cambios_prestados_en,
            eliminar_cambios_ajenos_en, hacer_checkin_en, tomar_en, traer_cambios_en,
        };
        use crate::ramas;

        correr_entorno_real("109", |env| {
            let admin_email = env.admin_fila.email.clone();
            let origen = env.crear_tarea(&admin_email, Rol::Administrador, "Origen ajenos 109");
            let destino = env.crear_tarea(&admin_email, Rol::Administrador, "Destino ajenos 109");

            let asg_origen = asignar_en(&env.estado_a, &origen.id, &admin_email).unwrap();
            env.registrar_ramas_de(&asg_origen);
            let rama_origen = asg_origen[0].rama_asociada.clone().unwrap();

            let tom_destino = tomar_en(&env.estado_a, &destino.id).unwrap();
            env.registrar_ramas_de(&tom_destino);
            let rama_destino = tom_destino[0].rama_asociada.clone().unwrap();

            // Commit en origen con 2 archivos prestables.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_origen).unwrap();
            let a1 = env.ws_ruta.join("ajeno-uno-109.txt");
            let a2 = env.ws_ruta.join("ajeno-dos-109.txt");
            std::fs::write(&a1, "original ajeno 109").unwrap();
            std::fs::write(&a2, "original dos 109").unwrap();
            Comando::cm()
                .arg("add")
                .args([a1.to_string_lossy().as_ref(), a2.to_string_lossy().as_ref()])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            hacer_checkin_en(
                &env.estado_a,
                &rama_origen,
                "Base prestamo 109",
                "",
                TipoTarea::Scripting,
            )
            .unwrap();
            cambiar_estado_en(&env.estado_a, &origen.id, EstadoTarea::EnProduccion).unwrap();

            // Trabajo propio en destino + préstamo de origen.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_destino).unwrap();
            let propio = env.ws_ruta.join("propio-109.txt");
            std::fs::write(&propio, "propio v1").unwrap();
            Comando::cm()
                .arg("add")
                .arg(propio.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            hacer_checkin_en(
                &env.estado_a,
                &rama_destino,
                "Propio inicial 109",
                "",
                TipoTarea::Scripting,
            )
            .unwrap();
            cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::EnProduccion).unwrap();

            let prestamo = traer_cambios_en(&env.estado_a, &destino.id, &origen.id, None).unwrap();

            // 1) Cambio sin check-in en archivo prestado: el polling lo detecta antes de guardarse.
            std::fs::write(&a1, "tocado sin checkin").unwrap();
            let pol1 = revisar_actualizaciones_en(&env.estado_a, Some(&destino.id)).unwrap();
            assert!(pol1.tocados_detectados.contains(&destino.id));
            let tras_local = env
                .estado_a
                .con_db(|db| commits::obtener_prestamo(db.conexion(), &prestamo.id))
                .unwrap();
            assert_eq!(
                tras_local.archivos_tocados,
                vec!["ajeno-uno-109.txt".to_string()]
            );

            // Limpiar el toque sin check-in vuelve el archivo al original.
            let limpio_local = eliminar_cambios_ajenos_en(&env.estado_a, &prestamo.id).unwrap();
            assert!(limpio_local.archivos_tocados.is_empty());
            assert_eq!(std::fs::read_to_string(&a1).unwrap(), "original ajeno 109");

            // 2) Tocar otro archivo prestado junto con uno propio y hacer check-in en Unity VC.
            std::fs::write(&a2, "alterado en checkin 109").unwrap();
            std::fs::write(&propio, "propio v2").unwrap();
            hacer_checkin_en(
                &env.estado_a,
                &rama_destino,
                "Cambio propio mezclando ajeno",
                "",
                TipoTarea::Scripting,
            )
            .unwrap();

            let tras_ci = env
                .estado_a
                .con_db(|db| commits::obtener_prestamo(db.conexion(), &prestamo.id))
                .unwrap();
            assert_eq!(
                tras_ci.archivos_tocados,
                vec!["ajeno-dos-109.txt".to_string()]
            );

            // También debe detectar desde cero vía polling por diff de check-in nuevo.
            env.estado_a
                .con_db(|db| commits::marcar_tocados(db.conexion(), &prestamo.id, &[]))
                .unwrap();
            let pol2 = revisar_actualizaciones_en(&env.estado_a, Some(&destino.id)).unwrap();
            assert!(pol2.tocados_detectados.contains(&destino.id));

            // Bloquea devolución y Terminada hasta limpiar cambios ajenos; valida guardia de rama.
            assert!(devolver_cambios_prestados_en(&env.estado_a, &prestamo.id).is_err());
            cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::EnRevision).unwrap();
            let err_term =
                cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::Terminada).unwrap_err();
            assert!(
                err_term.to_string().contains("cambios ajenos"),
                "{err_term}"
            );

            env.volver_a_dev();
            let err_guard = eliminar_cambios_ajenos_en(&env.estado_a, &prestamo.id).unwrap_err();
            assert!(
                err_guard.to_string().contains("cambia de rama"),
                "{err_guard}"
            );

            // Restaurar en la rama + check-in automático; preserva `propio-109.txt` v2.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_destino).unwrap();
            let limpio_ci = eliminar_cambios_ajenos_en(&env.estado_a, &prestamo.id).unwrap();
            assert!(limpio_ci.archivos_tocados.is_empty());
            assert!(limpio_ci.changeset_limpio.is_some());
            assert_eq!(std::fs::read_to_string(&a2).unwrap(), "original dos 109");
            assert_eq!(std::fs::read_to_string(&propio).unwrap(), "propio v2");

            // Polling posterior NO vuelve a marcar el check-in ya restaurado, y queda registrado en Unity VC.
            let pol3 = revisar_actualizaciones_en(&env.estado_a, Some(&destino.id)).unwrap();
            assert!(!pol3.tocados_detectados.contains(&destino.id));
            let commits_dest = env
                .estado_a
                .con_db(|db| commits::de_tarea(db.conexion(), &destino.id))
                .unwrap();
            assert!(commits_dest
                .iter()
                .any(|c| c.mensaje.contains("Se eliminaron cambios ajenos")));

            // Máquina B recibe la limpieza por ops/, ya se puede devolver y pasar a Terminada.
            env.sincronizar_b();
            let pb = commits::obtener_prestamo(env.db_b.conexion(), &prestamo.id).unwrap();
            assert!(pb.archivos_tocados.is_empty());
            assert!(pb.changeset_limpio.is_some());

            devolver_cambios_prestados_en(&env.estado_a, &prestamo.id).unwrap();
            assert!(!a1.exists());
            assert!(!a2.exists());
            assert_eq!(std::fs::read_to_string(&propio).unwrap(), "propio v2");
            cambiar_estado_en(&env.estado_a, &destino.id, EstadoTarea::Terminada).unwrap();
        });
    }

    /// #283: ramas hijas de `/main/dev` creadas a mano (como desde Plastic) se vuelven
    /// tareas: la primera vuelta solo las ve, la segunda crea la tarea general (En
    /// producción, asignada a su dueño) y la subtarea de su rama hija; las ramas base
    /// ya unidas a dev (`T-101`, `T-102`, `T-104`) entran terminadas y `T-103` en
    /// producción; B las recibe iguales y otra vuelta no duplica nada.
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_ramas_existentes() {
        use crate::cm::Comando;
        use crate::ramas_existentes::revisar_en;

        correr_entorno_real("283", |env| {
            let sufijo = chrono::Local::now().format("%H%M%S").to_string();
            let grande = format!("/main/dev/PruebaRamas{sufijo}");
            let mini = format!("{grande}/MiniTarea");
            for rama in [&grande, &mini] {
                Comando::cm()
                    .args(["branch", "create"])
                    .arg(format!("br:{rama}@{}", env.repo_cm))
                    .exigir_exito(&env.estado_a)
                    .unwrap();
                env.ramas_creadas.push(rama.clone());
            }
            let admin = env.admin_fila.email.clone();
            let de_rama = |db: &Db, rama: &str| {
                db_tareas::listar(db.conexion())
                    .unwrap()
                    .into_iter()
                    .find(|t| {
                        t.rama_asociada
                            .as_deref()
                            .is_some_and(|r| r.eq_ignore_ascii_case(rama))
                    })
            };

            assert!(revisar_en(&env.estado_a, &admin).unwrap().is_empty());
            let creadas = revisar_en(&env.estado_a, &admin).unwrap();
            assert!(creadas.len() >= 2, "{creadas:?}");

            let (g, m) = env
                .estado_a
                .con_db(|db| Ok((de_rama(db, &grande).unwrap(), de_rama(db, &mini).unwrap())))
                .unwrap();
            assert_eq!(g.titulo, format!("Prueba Ramas {sufijo}"));
            assert_eq!(g.estado, EstadoTarea::EnProduccion);
            assert_eq!(g.tarea_padre_id, None);
            assert_eq!(g.asignado_a.as_deref(), Some(admin.as_str()));
            assert_eq!(m.titulo, "Mini Tarea");
            assert_eq!(m.tarea_padre_id.as_deref(), Some(g.id.as_str()));
            assert_eq!(m.estado, EstadoTarea::EnProduccion);

            let estado_base = |rama: &str| {
                env.estado_a
                    .con_db(|db| Ok(de_rama(db, rama).map(|t| t.estado)))
                    .unwrap()
            };
            for rama in ["/main/dev/T-101", "/main/dev/T-102", "/main/dev/T-104"] {
                assert_eq!(estado_base(rama), Some(EstadoTarea::Terminada), "{rama}");
            }
            assert_eq!(
                estado_base("/main/dev/T-103"),
                Some(EstadoTarea::EnProduccion)
            );

            // Otra vuelta no duplica; B recibe lo mismo.
            assert!(revisar_en(&env.estado_a, &admin).unwrap().is_empty());
            env.sincronizar_b();
            let gb = de_rama(&env.db_b, &grande).unwrap();
            let mb = de_rama(&env.db_b, &mini).unwrap();
            assert_eq!(
                (gb.id, gb.estado),
                (g.id.clone(), EstadoTarea::EnProduccion)
            );
            assert_eq!(mb.tarea_padre_id.as_deref(), Some(g.id.as_str()));
            let total_a = env
                .estado_a
                .con_db(|db| db_tareas::listar(db.conexion()))
                .unwrap()
                .len();
            assert_eq!(
                db_tareas::listar(env.db_b.conexion()).unwrap().len(),
                total_a
            );

            // Como en VirusTF: T-101 ya está unida a dev (entró terminada), pero alguien sigue
            // trabajando en ella. Con cambios sin check-in en esa rama se reactiva, también en B.
            let t101 = env
                .estado_a
                .con_db(|db| Ok(de_rama(db, "/main/dev/T-101").unwrap()))
                .unwrap();
            crate::ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, "/main/dev/T-101").unwrap();
            let pendiente = env.ws_ruta.join(format!("pendiente-283-{sufijo}.txt"));
            std::fs::write(&pendiente, "trabajo despues del merge").unwrap();
            Comando::cm()
                .arg("add")
                .arg(pendiente.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let estado_t101 = || {
                env.estado_a
                    .con_db(|db| Ok(de_rama(db, "/main/dev/T-101").unwrap().estado))
                    .unwrap()
            };
            let reactivadas = revisar_en(&env.estado_a, &admin);
            // El polling normal (cierre por merge, #104) no la vuelve a cerrar mientras haya
            // cambios sin check-in: antes se cerraba y reactivaba en cada vuelta.
            let polling = crate::comandos::eventos::revisar_actualizaciones_en(&env.estado_a, None);
            let tras_polling = estado_t101();
            let _ = Comando::cm()
                .args(["undo", "-r", "."])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a);
            let _ = std::fs::remove_file(&pendiente);
            assert_eq!(reactivadas.unwrap(), std::slice::from_ref(&t101.id));
            let polling = polling.unwrap();
            assert!(!polling.tareas_cerradas.contains(&t101.id), "{polling:?}");
            assert_eq!(tras_polling, EstadoTarea::EnProduccion);
            env.sincronizar_b();
            assert_eq!(
                de_rama(&env.db_b, "/main/dev/T-101").unwrap().estado,
                EstadoTarea::EnProduccion
            );
            // Las demás ramas unidas y sin trabajo siguen terminadas.
            assert_eq!(estado_base("/main/dev/T-102"), Some(EstadoTarea::Terminada));
        });
    }

    /// #225: check-ins directos en `/main/dev` (como desde Plastic) → tarea roja,
    /// sin duplicar, con los check-ins siguientes sumados; se replica en B; se
    /// puede mandar a revisión pero no autorizar; el traslado la saca de rojo, deja
    /// `dev` sin esos cambios y la rama de la tarea con ellos, y el merge
    /// autorizado los devuelve a `dev` sin conflictos. Al final borra de `/main/dev`
    /// todos los changesets que creó (y la rama de la tarea).
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_cambios_directos() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::{autorizar_merge_en, cambiar_estado_en};
        use crate::ramas::{self, RAMA_DEV, RAMA_MAIN};

        correr_entorno_real("225", |env| {
            let cabeza = |env: &EntornoRealPrueba, rama: &str| -> i64 {
                let sal = Comando::cm()
                    .args(["find", "changeset"])
                    .arg(format!(
                        "where branch='{rama}' on repository '{}'",
                        env.repo_cm
                    ))
                    .args(["--format={changesetid}", "--nototal"])
                    .exigir_exito(&env.estado_a)
                    .unwrap();
                sal.lines()
                    .filter_map(|l| l.trim().parse::<i64>().ok())
                    .max()
                    .unwrap()
            };
            let leer = |env: &EntornoRealPrueba, archivo: &str| -> Option<String> {
                Comando::cm()
                    .args(["update", "."])
                    .en(&env.ws_ruta)
                    .exigir_exito(&env.estado_a)
                    .unwrap();
                std::fs::read_to_string(env.ws_ruta.join(archivo))
                    .ok()
                    .map(|t| t.replace("\r\n", "\n"))
            };

            // Changesets que la prueba deja en /main/dev, para borrarlos al final.
            let mut en_dev: Vec<i64> = Vec::new();
            let mut cs_merge: Option<i64> = None;
            let mut rama_tarea: Option<String> = None;
            let admin = env.admin_fila.email.clone();
            let archivo = format!("directo-225-{}.txt", chrono::Local::now().format("%H%M%S"));

            let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, RAMA_DEV).unwrap();
                // La historia de dev anterior a configurar el proyecto no cuenta.
                let r0 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert!(r0.cambios_directos.is_empty(), "{:?}", r0.cambios_directos);

                // 1) Check-in directo en /main/dev, como desde Plastic (sin pasar por la app).
                env.commit_real(&archivo, "cambio directo\n", "checkin directo prueba 225");
                let cs1 = cabeza(env, RAMA_DEV);
                en_dev.push(cs1);
                let r1 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert_eq!(r1.cambios_directos.len(), 1, "debe crear la tarea roja");
                let id = r1.cambios_directos[0].clone();
                let roja = env
                    .estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &id))
                    .unwrap();
                let cd = roja.cambios_directos.clone().unwrap();
                assert!(cd.pendiente());
                assert_eq!(cd.rama, RAMA_DEV);
                assert_eq!(
                    cd.changesets
                        .iter()
                        .map(|x| x.changeset)
                        .collect::<Vec<_>>(),
                    [cs1]
                );
                assert!(
                    cd.changesets[0]
                        .archivos
                        .iter()
                        .any(|a| a.ends_with(&archivo)),
                    "{:?}",
                    cd.changesets[0].archivos
                );
                assert_eq!(cd.changesets[0].autor, admin);
                assert_eq!(roja.asignado_a.as_deref(), Some(admin.as_str()));
                assert_eq!(roja.estado, EstadoTarea::EnProduccion);
                assert!(roja.rama_asociada.is_none());

                // Otra revisión no la duplica.
                let r2 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert!(r2.cambios_directos.is_empty());

                // 2) Un segundo check-in directo se suma a la misma tarea roja.
                env.commit_real(
                    &archivo,
                    "cambio directo\nsegunda linea\n",
                    "segundo directo 225",
                );
                let cs2 = cabeza(env, RAMA_DEV);
                en_dev.push(cs2);
                let r3 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert_eq!(r3.cambios_directos, std::slice::from_ref(&id));
                let roja = env
                    .estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), &id))
                    .unwrap();
                assert_eq!(
                    roja.cambios_directos
                        .as_ref()
                        .unwrap()
                        .changesets
                        .iter()
                        .map(|x| x.changeset)
                        .collect::<Vec<_>>(),
                    [cs1, cs2]
                );

                // 3) La máquina B la ve igual.
                env.sincronizar_b();
                let roja_b = db_tareas::obtener(env.db_b.conexion(), &id).unwrap();
                assert_eq!(roja_b.cambios_directos, roja.cambios_directos);
                assert_eq!(roja_b.asignado_a, roja.asignado_a);

                // 4) Se puede mandar a revisión, pero no autorizar el merge.
                cambiar_estado_en(&env.estado_a, &id, EstadoTarea::EnRevision).unwrap();
                let err = autorizar_merge_en(&env.estado_a, &id).unwrap_err();
                assert!(err.to_string().contains("trasládalos"), "{err}");

                // 5) Trasladar: rama de la tarea con los cambios, dev sin ellos.
                let t = crate::cambios_directos::trasladar_en(&env.estado_a, &id).unwrap();
                let cd = t.cambios_directos.clone().unwrap();
                let rama = cd.rama_traslado.clone().unwrap();
                rama_tarea = Some(rama.clone());
                env.registrar_rama(rama.clone());
                en_dev.extend(cd.changesets_reversion.iter().rev());
                assert!(!cd.pendiente());
                assert_eq!(cd.changesets_reversion.len(), 2);
                assert_eq!(cd.trasladado_por.as_deref(), Some(admin.as_str()));
                assert_eq!(t.rama_asociada.as_deref(), Some(rama.as_str()));
                assert!(rama.starts_with(&format!("{RAMA_DEV}/{id}-")), "{rama}");
                let ws =
                    crate::cm::lectura::rama_actual_workspace(&env.estado_a, &env.ws_ruta).unwrap();
                assert_eq!(ws.rama, RAMA_DEV, "el workspace vuelve a donde estaba");
                assert_eq!(leer(env, &archivo), None, "dev ya no tiene el archivo");
                ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama).unwrap();
                assert_eq!(
                    leer(env, &archivo).as_deref(),
                    Some("cambio directo\nsegunda linea\n"),
                    "la rama de la tarea tiene los dos check-ins"
                );
                ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, RAMA_DEV).unwrap();

                // 6) La reversión no se toma como otro check-in directo.
                let r4 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert!(r4.cambios_directos.is_empty(), "{:?}", r4.cambios_directos);
                let rojas = env
                    .estado_a
                    .con_db(|db| db_tareas::listar(db.conexion()))
                    .unwrap()
                    .into_iter()
                    .filter(|t| t.cambios_directos.is_some())
                    .count();
                assert_eq!(rojas, 1);

                // 7) B recibe el traslado.
                env.sincronizar_b();
                let t_b = db_tareas::obtener(env.db_b.conexion(), &id).unwrap();
                assert_eq!(t_b.cambios_directos, t.cambios_directos);
                assert_eq!(t_b.rama_asociada, t.rama_asociada);

                // 8) Ya trasladada, el merge autorizado la devuelve a dev sin conflicto.
                let aut = autorizar_merge_en(&env.estado_a, &id).unwrap();
                assert!(aut.conflicto.is_none(), "{:?}", aut.conflicto);
                cs_merge = Some(cabeza(env, RAMA_DEV));
                assert_eq!(
                    leer(env, &archivo).as_deref(),
                    Some("cambio directo\nsegunda linea\n"),
                    "dev recibe los cambios por el merge de la tarea"
                );
                let r5 = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
                assert!(
                    r5.cambios_directos.is_empty(),
                    "el merge no es un check-in directo"
                );
            }));

            // Limpieza de /main/dev: el workspace sale de dev, se borra la cabeza (el
            // merge de la tarea), la rama de la tarea y después la reversión y los
            // check-ins directos, del más nuevo al más viejo.
            let _ = ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, RAMA_MAIN);
            en_dev.sort_unstable();
            en_dev.dedup();
            let borrar_cs = |cs: i64| {
                let _ = Comando::cm()
                    .args(["changeset", "delete", &format!("cs:{cs}@{}", env.repo_cm)])
                    .ejecutar(&env.estado_a);
            };
            if let Some(cs) = cs_merge {
                borrar_cs(cs);
            }
            if let Some(ref rama) = rama_tarea {
                let _ = Comando::cm()
                    .args(["branch", "delete", "--delete-changesets"])
                    .arg(format!("br:{rama}@{}", env.repo_cm))
                    .ejecutar(&env.estado_a);
            }
            for cs in en_dev.iter().rev() {
                borrar_cs(*cs);
            }
            let quedan = Comando::cm()
                .args(["find", "changeset"])
                .arg(format!(
                    "where branch='{RAMA_DEV}' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={changesetid}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap_or_default();
            let sobran: Vec<i64> = quedan
                .lines()
                .filter_map(|l| l.trim().parse::<i64>().ok())
                .filter(|cs| en_dev.contains(cs) || Some(*cs) == cs_merge)
                .collect();
            if let Err(p) = resultado {
                std::panic::resume_unwind(p);
            }
            assert!(sobran.is_empty(), "quedaron en /main/dev: {sobran:?}");
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_alerta_rama_ajena() {
        use crate::cm::Comando;
        use crate::comandos::eventos::revisar_actualizaciones_en;
        use crate::comandos::tareas::asignar_en;
        use crate::ramas;

        correr_entorno_real("111", |env| {
            let compa = "compa.ajeno@ejemplo.com";
            env.crear_usuario(compa, Rol::Desarrollador);
            let admin_email = env.admin_fila.email.clone();

            let ajena = env.crear_tarea(&admin_email, Rol::Administrador, "Rama ajena 111");
            let propia = env.crear_tarea(&admin_email, Rol::Administrador, "Rama propia 111");

            let asg_ajena = asignar_en(&env.estado_a, &ajena.id, compa).unwrap();
            env.registrar_ramas_de(&asg_ajena);
            let rama_ajena = asg_ajena[0].rama_asociada.clone().unwrap();

            let asg_propia = asignar_en(&env.estado_a, &propia.id, &admin_email).unwrap();
            env.registrar_ramas_de(&asg_propia);
            let rama_propia = asg_propia[0].rama_asociada.clone().unwrap();

            // 1) Cambios exclusivos .meta en /main/dev NO generan falsa alarma.
            env.volver_a_dev();
            let meta_dev = env.ws_ruta.join("AutoUnity.cs.meta");
            std::fs::write(&meta_dev, "guid: 123").unwrap();
            Comando::cm()
                .arg("add")
                .arg(meta_dev.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let pol_meta = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            assert!(pol_meta.alerta_rama_ajena.is_none());

            // 2) Cambio real sin check-in en /main/dev dispara alerta, sugiere rama propia y NO deshace nada.
            let dev_real = env.ws_ruta.join("cambio-en-dev-111.txt");
            std::fs::write(&dev_real, "contenido sin perder 111").unwrap();
            Comando::cm()
                .arg("add")
                .arg(dev_real.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let pol_dev = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            let alerta_dev = pol_dev
                .alerta_rama_ajena
                .expect("debe alertar cambio real en /main/dev");
            assert_eq!(alerta_dev.tarea_ajena_id, None);
            assert_eq!(
                alerta_dev.rama_sugerida.as_deref(),
                Some(rama_propia.as_str())
            );
            assert_eq!(
                alerta_dev.archivos,
                vec!["cambio-en-dev-111.txt".to_string()]
            );
            assert_eq!(
                std::fs::read_to_string(&dev_real).unwrap(),
                "contenido sin perder 111"
            );

            // Limpiamos antes de cambiar de rama en el workspace.
            ramas::descartar_cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();
            let _ = std::fs::remove_file(&meta_dev);
            let _ = std::fs::remove_file(&dev_real);

            // 3) En rama de otro compañero (`compa`): cambio sin check-in y luego check-in directo.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_ajena).unwrap();
            let arch_ajeno = env.ws_ruta.join("edicion-ajena-111.txt");
            std::fs::write(&arch_ajeno, "editado en rama ajena").unwrap();
            Comando::cm()
                .arg("add")
                .arg(arch_ajeno.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();

            let pol_ajena = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            let alerta_aj = pol_ajena
                .alerta_rama_ajena
                .expect("debe alertar cambio pendiente en rama ajena");
            assert_eq!(alerta_aj.tarea_ajena_id.as_deref(), Some(ajena.id.as_str()));
            assert_eq!(alerta_aj.dueno_rama.as_deref(), Some(compa));
            assert_eq!(
                alerta_aj.rama_sugerida.as_deref(),
                Some(rama_propia.as_str())
            );
            assert!(arch_ajeno.exists());

            // Simular check-in directo hecho desde Unity VC en la rama ajena.
            Comando::cm()
                .args(["checkin", "--all", "-c=Checkin equivocado 111"])
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let pol_ci = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            let alerta_ci = pol_ci
                .alerta_rama_ajena
                .expect("debe alertar check-in propio reciente en rama ajena");
            assert_eq!(alerta_ci.tarea_ajena_id.as_deref(), Some(ajena.id.as_str()));
            assert!(alerta_ci
                .archivos
                .iter()
                .any(|a| a.contains("edicion-ajena-111.txt")));

            // 4) En la rama propia asignada NO dispara alerta aunque tenga cambios reales.
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_propia).unwrap();
            let arch_mio = env.ws_ruta.join("mio-111.txt");
            std::fs::write(&arch_mio, "mio OK").unwrap();
            Comando::cm()
                .arg("add")
                .arg(arch_mio.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let pol_propia = revisar_actualizaciones_en(&env.estado_a, None).unwrap();
            assert!(pol_propia.alerta_rama_ajena.is_none());

            ramas::descartar_cambios_pendientes(&env.estado_a, &env.ws_ruta).unwrap();
            let _ = std::fs::remove_file(&arch_mio);
        });
    }

    /// **Máquina B para la comprobación en pantalla** (CLAUDE.md, "Comprobación en
    /// pantalla"). La app de escritorio (máquina A, Administrador) ya entró a
    /// `BranchBoard-Pruebas`, eligió la carpeta compartida y creó al Desarrollador
    /// `BB_UI_DEV`. Esta prueba hace de otra máquina sobre la misma carpeta:
    ///
    /// - `BB_UI_ACCION=sembrar`: el Desarrollador crea 3 tareas (quedan pendientes
    ///   de aprobación) y propone una edición sobre cada tarea cuyo título empiece
    ///   por `A1 editable UI` (creadas antes por el Administrador en la app).
    /// - `BB_UI_ACCION=comprobar`: reconstruye la máquina B desde `ops/` e imprime
    ///   cómo quedó cada tarea y qué notificaciones recibió el Desarrollador, para
    ///   compararlo con lo que se hizo con clics en la app.
    ///
    /// `BB_UI_PROYECTO_LOCAL` es la carpeta del proyecto en la app
    /// (`%LocalAppData%\BranchBoard\proyectos\<proyecto>`); de ahí solo se leen la
    /// llave pública y la fila del Administrador.
    #[test]
    #[ignore = "acompaña a la app abierta: correr a mano con BB_UI_PROYECTO_LOCAL, BB_UI_CARPETA_COMPARTIDA y BB_UI_ACCION"]
    fn entorno_real_ui_maquina_b() {
        let local_a = PathBuf::from(
            std::env::var("BB_UI_PROYECTO_LOCAL").expect("falta BB_UI_PROYECTO_LOCAL"),
        );
        let accion = std::env::var("BB_UI_ACCION").expect("falta BB_UI_ACCION");
        let dev = std::env::var("BB_UI_DEV").unwrap_or_else(|_| DEV.to_string());

        let admin_fila = {
            let db_a = Db::abrir(&local_a).unwrap();
            usuarios::listar(db_a.conexion())
                .unwrap()
                .into_iter()
                .find(|u| u.rol == Rol::Administrador)
                .expect("sin Administrador en la base de la app")
        };

        let maquina_b = tempfile::tempdir().unwrap();
        let local_b = maquina_b
            .path()
            .join("proyectos")
            .join(local_a.file_name().unwrap());
        let db_b = Db::abrir(&local_b).unwrap();
        usuarios::insertar(db_b.conexion(), &admin_fila).unwrap();

        let sincronizar_b = || {
            let ahora = Utc::now() + chrono::Duration::minutes(5);
            let sync =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            assert_eq!(sync.descartados, 0, "no debe descartar eventos válidos");
            sync
        };
        println!("máquina B sincronizó: {:?}", sincronizar_b());

        let rol_dev = rol_de(db_b.conexion(), &dev).unwrap();
        assert_eq!(
            rol_dev,
            Some(Rol::Desarrollador),
            "el Administrador debe crear antes al Desarrollador desde la app"
        );

        match accion.as_str() {
            "sembrar" => {
                let autor = AutorTarea {
                    email: &dev,
                    rol: Rol::Desarrollador,
                };
                for n in 1..=3 {
                    let t = crear(
                        db_b.conexion(),
                        &autor,
                        &DatosNuevaTarea {
                            titulo: format!("A1 pendiente UI {n}"),
                            detalles: String::new(),
                            tipo: TipoTarea::Scripting,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                        },
                        &crate::modelo::ahora_iso(),
                        &crate::modelo::hoy_local(),
                    )
                    .unwrap();
                    assert!(t.pendiente_aprobacion);
                    println!("sembrada {} «{}» (pendiente de aprobación)", t.id, t.titulo);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let editables: Vec<Tarea> = db_tareas::listar(db_b.conexion())
                    .unwrap()
                    .into_iter()
                    .filter(|t| t.titulo.starts_with("A1 editable UI"))
                    .collect();
                for t in editables {
                    let r = proponer_edicion(
                        db_b.conexion(),
                        &autor,
                        &t.id,
                        &format!("{} (editada por B)", t.titulo),
                        "Detalle propuesto desde la máquina B",
                        Some("Comprobación en pantalla"),
                        &crate::modelo::ahora_iso(),
                        &crate::modelo::hoy_local(),
                    )
                    .unwrap();
                    assert!(r.tarea.edicion_pendiente);
                    println!("edición propuesta sobre {} → «{}»", t.id, r.tarea.titulo);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            "comprobar" => {
                for t in db_tareas::listar(db_b.conexion()).unwrap() {
                    println!(
                        "{} | «{}» | estado={:?} | pendiente={} | edicion_pendiente={} | eliminada={} | sprint={:?}",
                        t.id, t.titulo, t.estado, t.pendiente_aprobacion, t.edicion_pendiente, t.eliminada, t.sprint_id
                    );
                }
                for n in notificaciones::de_usuario(db_b.conexion(), &dev).unwrap() {
                    println!("notificación al Desarrollador: {:?}", n.tipo);
                }
            }
            otra => panic!("BB_UI_ACCION desconocida: {otra}"),
        }
    }
    #[test]
    fn fecha_de_finalizacion_conserva_el_dia_del_emisor_y_compatibilidad() {
        let colombia = chrono::FixedOffset::west_opt(5 * 3600).unwrap();
        let ahora = "2026-11-17T01:00:00.000Z";
        assert_eq!(fecha_de_iso_en_zona(ahora, &colombia), "2026-11-16");
        assert_eq!(fecha_de_iso_en_zona(ahora, &chrono::Utc), "2026-11-17");
        let anterior: PayloadCambiarEstado = serde_json::from_value(serde_json::json!({
            "id": "T-101", "estado": "terminada"
        }))
        .unwrap();
        assert_eq!(anterior.fecha_completada, None);

        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let admin = AutorTarea {
            email: ADMIN,
            rol: Rol::Administrador,
        };
        let tarea = crear(
            c,
            &admin,
            &datos_base("Fecha local"),
            "2026-11-17T00:59:00.000Z",
            "2026-11-16",
        )
        .unwrap();
        let nuevo = PayloadCambiarEstado {
            id: tarea.id.clone(),
            estado: EstadoTarea::Terminada,
            fecha_completada: Some(fecha_de_iso_en_zona(ahora, &colombia)),
        };
        let mut evento = Evento::nuevo(
            "cambiar_estado",
            Some(&tarea.id),
            ADMIN,
            serde_json::to_value(&nuevo).unwrap(),
        );
        evento.timestamp = ahora.into();
        eventos::publicar(c, &evento, |tx| {
            aplicar_cambiar_estado(tx, ADMIN, Some(Rol::Administrador), &nuevo, ahora).map(|_| ())
        })
        .unwrap();
        assert_eq!(
            db_tareas::obtener(c, &tarea.id)
                .unwrap()
                .fecha_completada
                .as_deref(),
            Some("2026-11-16")
        );
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        assert_eq!(
            db_tareas::obtener(e.db_b.conexion(), &tarea.id)
                .unwrap()
                .fecha_completada
                .as_deref(),
            Some("2026-11-16")
        );
    }

    #[test]
    fn revision_elige_revisor_valida_autorizacion_rechaza_y_sincroniza() {
        let e = Escenario::nuevo();
        let c = e.db_a.conexion();
        let admin = AutorTarea {
            email: ADMIN,
            rol: Rol::Administrador,
        };
        let lider = AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        };
        let dev = AutorTarea {
            email: DEV,
            rol: Rol::Desarrollador,
        };
        let tester = AutorTarea {
            email: TESTER,
            rol: Rol::Tester,
        };

        // T-101 (Líder) con T-101-1 y T-101-2; T-102 individual (Líder).
        crear_con_subtareas(
            c,
            &lider,
            &DatosNuevaTareaConSubtareas {
                titulo: "Sistema".into(),
                detalles: String::new(),
                tipo: TipoTarea::Scripting,
                tarea_padre_id: None,
                sprint_id: None,
                backlog_id: None,
                con_fecha: false,
                fecha_limite: None,
                subtareas: vec![
                    DatosSubtareaNueva {
                        tipo: TipoTarea::UiInterfaz,
                        titulo: "Botones".into(),
                        detalles: String::new(),
                    },
                    DatosSubtareaNueva {
                        tipo: TipoTarea::Audio,
                        titulo: "Click".into(),
                        detalles: String::new(),
                    },
                ],
            },
            "2026-11-15T16:00:01.000Z",
            HOY,
        )
        .unwrap();
        crear(
            c,
            &lider,
            &datos_base("Individual"),
            "2026-11-15T16:00:02.000Z",
            HOY,
        )
        .unwrap();

        // Dev toma T-101-1 y la manda a revisión: T-101 hereda a dev como responsable.
        tomar(
            c,
            &dev,
            "T-101-1",
            simular_ramas_cadena,
            "2026-11-15T16:00:03.000Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &dev,
            "T-101-1",
            EstadoTarea::EnProduccion,
            "2026-11-15T16:00:04.000Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &dev,
            "T-101-1",
            EstadoTarea::EnRevision,
            "2026-11-15T16:00:05.000Z",
        )
        .unwrap();
        assert_eq!(
            db_tareas::obtener(c, "T-101")
                .unwrap()
                .asignado_a
                .as_deref(),
            Some(DEV)
        );

        // 1. Elegir revisor: solo Líder/Admin, solo a un Líder/Admin, solo en revisión;
        //    con revisor puesto, solo el Administrador lo cambia.
        let err =
            asignar_revision(c, &dev, "T-101-1", LIDER, "2026-11-15T16:00:06.000Z").unwrap_err();
        assert_eq!(err.codigo(), "sin_permiso");
        let err =
            asignar_revision(c, &lider, "T-101-1", TESTER, "2026-11-15T16:00:07.000Z").unwrap_err();
        assert!(err.to_string().contains("no es Líder ni Administrador"));
        let err =
            asignar_revision(c, &lider, "T-101-2", LIDER, "2026-11-15T16:00:08.000Z").unwrap_err();
        assert!(err.to_string().contains("en revisión"));
        let t = asignar_revision(
            c,
            &lider,
            "T-101-1",
            " Lider@VirusTF.dev ",
            "2026-11-15T16:00:09.000Z",
        )
        .unwrap();
        assert_eq!(t.lider_revision_asignado.as_deref(), Some(LIDER));
        assert!(notificaciones::de_usuario(c, LIDER)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::RevisionAsignada
                && n.tarea_id.as_deref() == Some("T-101-1")));
        let err =
            asignar_revision(c, &lider, "T-101-1", ADMIN, "2026-11-15T16:00:10.000Z").unwrap_err();
        assert!(err.to_string().contains("solo el Administrador"));
        let t = asignar_revision(c, &admin, "T-101-1", ADMIN, "2026-11-15T16:00:11.000Z").unwrap();
        assert_eq!(t.lider_revision_asignado.as_deref(), Some(ADMIN));

        // 2. Plan de autorización, sin tocar el servidor.
        //    Tester no tiene a cargo la tarea padre: sin permiso. Dev sí (subtarea → rama del padre).
        assert_eq!(
            plan_de_autorizacion(c, &tester, "T-101-1")
                .unwrap_err()
                .codigo(),
            "sin_permiso"
        );
        let plan = plan_de_autorizacion(c, &dev, "T-101-1").unwrap();
        let rama_padre = db_tareas::obtener(c, "T-101")
            .unwrap()
            .rama_asociada
            .unwrap();
        assert_eq!(plan.origen, "/main/dev/T-101-sistema/T-101-1-botones");
        assert_eq!(plan.destino, rama_padre);
        assert!(!plan.merge_directo);
        //    T-101 no está en revisión y T-102 no tiene rama.
        let err = plan_de_autorizacion(c, &lider, "T-101").unwrap_err();
        assert!(err.to_string().contains("no está en revisión"));
        let err = plan_de_autorizacion(c, &lider, "T-102").unwrap_err();
        assert!(err.to_string().contains("no está en revisión"));
        //    Líder sobre su propia tarea en producción: merge directo hacia /main/dev.
        tomar(
            c,
            &lider,
            "T-102",
            simular_ramas_cadena,
            "2026-11-15T16:00:12.000Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &lider,
            "T-102",
            EstadoTarea::EnProduccion,
            "2026-11-15T16:00:13.000Z",
        )
        .unwrap();
        let plan = plan_de_autorizacion(c, &lider, "T-102").unwrap();
        assert!(plan.merge_directo);
        assert_eq!(plan.destino, "/main/dev");
        assert_eq!(plan.origen, "/main/dev/T-102-individual");
        //    El Administrador no puede saltarse la revisión de una tarea ajena.
        let err = plan_de_autorizacion(c, &admin, "T-102").unwrap_err();
        assert!(err.to_string().contains("no está en revisión"));
        //    Préstamo vigente bloquea el merge.
        commits::insertar_prestamo(
            c,
            &commits::CambioPrestado {
                id: "p7".into(),
                tarea_id: "T-101-1".into(),
                origen_id: "T-102".into(),
                hash: None,
                autor: DEV.into(),
                fecha: HOY.into(),
                archivos: vec!["Assets/a.cs".into()],
                archivos_tocados: vec![],
                quitado_en: None,
                quitado_por: None,
                changeset_merge: None,
                changeset_limpio: None,
            },
        )
        .unwrap();
        let err = plan_de_autorizacion(c, &admin, "T-101-1").unwrap_err();
        assert!(err.to_string().contains("cambios prestados de T-102"));
        commits::quitar_prestamo(c, "p7", DEV, HOY).unwrap();

        // 3. Merge hecho: T-101-1 termina y T-101 se recalcula (T-101-2 sigue por hacer).
        let tareas = registrar_merge_autorizado(
            c,
            &dev,
            "T-101-1",
            &rama_padre,
            Some(70),
            "2026-11-15T16:00:14.000Z",
        )
        .unwrap();
        let sub1 = tareas.iter().find(|t| t.id == "T-101-1").unwrap();
        assert_eq!(sub1.estado, EstadoTarea::Terminada);
        assert_eq!(sub1.fecha_completada.as_deref(), Some("2026-11-15"));
        assert_eq!(
            tareas.iter().find(|t| t.id == "T-101").unwrap().estado,
            EstadoTarea::EnProduccion
        );
        let err = plan_de_autorizacion(c, &lider, "T-101-1").unwrap_err();
        assert!(err.to_string().contains("ya está terminada"));

        // 4. Rechazar: motivo obligatorio, solo en revisión, permisos; vuelve a producción con
        //    motivo y notifica al responsable.
        cambiar_estado(
            c,
            &lider,
            "T-102",
            EstadoTarea::EnRevision,
            "2026-11-15T16:00:15.000Z",
        )
        .unwrap();
        assert_eq!(
            rechazar_revision(c, &dev, "T-102", "x", "2026-11-15T16:00:16.000Z")
                .unwrap_err()
                .codigo(),
            "sin_permiso"
        );
        let err =
            rechazar_revision(c, &lider, "T-102", "  ", "2026-11-15T16:00:17.000Z").unwrap_err();
        assert!(err.to_string().contains("motivo"));
        let err = rechazar_revision(
            c,
            &lider,
            "T-101-1",
            "ya terminó",
            "2026-11-15T16:00:18.000Z",
        )
        .unwrap_err();
        assert!(err.to_string().contains("en revisión"));
        let tareas = rechazar_revision(
            c,
            &admin,
            "T-102",
            "Falta pulir",
            "2026-11-15T16:00:19.000Z",
        )
        .unwrap();
        let t102 = tareas.iter().find(|t| t.id == "T-102").unwrap();
        assert_eq!(t102.estado, EstadoTarea::EnProduccion);
        assert_eq!(t102.motivo_rechazo.as_deref(), Some("Falta pulir"));
        assert!(notificaciones::de_usuario(c, LIDER)
            .unwrap()
            .iter()
            .any(
                |n| n.tipo == TipoNotificacion::TareaRechazada && n.cuerpo.contains("Falta pulir")
            ));

        //    Rechazar una tarea general baja todo su subárbol (también la subtarea ya terminada).
        tomar(
            c,
            &dev,
            "T-101-2",
            simular_ramas_cadena,
            "2026-11-15T16:00:20.000Z",
        )
        .unwrap();
        cambiar_estado(
            c,
            &dev,
            "T-101-2",
            EstadoTarea::EnProduccion,
            "2026-11-15T16:00:21.000Z",
        )
        .unwrap();
        let r = cambiar_estado(
            c,
            &dev,
            "T-101-2",
            EstadoTarea::EnRevision,
            "2026-11-15T16:00:22.000Z",
        )
        .unwrap();
        assert_eq!(
            r.tareas.iter().find(|t| t.id == "T-101").unwrap().estado,
            EstadoTarea::EnRevision
        );
        let tareas =
            rechazar_revision(c, &lider, "T-101", "Rehacer", "2026-11-15T16:00:23.000Z").unwrap();
        assert!(tareas
            .iter()
            .filter(|t| t.id.starts_with("T-101"))
            .all(|t| t.estado == EstadoTarea::EnProduccion));
        assert!(notificaciones::de_usuario(c, DEV)
            .unwrap()
            .iter()
            .any(|n| n.tipo == TipoNotificacion::TareaRechazada && n.cuerpo.contains("Rehacer")));

        // 5. Máquina B reproduce todo y queda igual (estados, revisor, motivos, notificaciones).
        let sync = e.sincronizar_b();
        assert_eq!(sync.descartados, 0);
        for id in ["T-101", "T-101-1", "T-101-2", "T-102"] {
            let a = db_tareas::obtener(c, id).unwrap();
            let b = db_tareas::obtener(e.db_b.conexion(), id).unwrap();
            assert_eq!(a, b, "{id} distinta en B");
        }
        let en_b = notificaciones::de_usuario(e.db_b.conexion(), LIDER).unwrap();
        assert!(en_b
            .iter()
            .any(|n| n.tipo == TipoNotificacion::RevisionAsignada));
        assert!(en_b
            .iter()
            .any(|n| n.tipo == TipoNotificacion::TareaRechazada));
    }

    /// #207: "Resolver en Unity VC" deja el workspace en la rama destino del merge
    /// que chocó y no cambia de rama si hay cambios sin check-in. No abre Unity VC
    /// (eso es `cm::sesion::abrir_plastic_en_workspace`, probado a mano).
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_preparar_resolucion_de_conflicto() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::cm::Comando;
        use crate::comandos::tareas::{
            autorizar_merge_en, cambiar_estado_en, preparar_resolucion_conflicto_en, tomar_en,
        };
        use crate::ramas;

        correr_entorno_real("207", |env| {
            let admin_email = env.admin_fila.email.clone();
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 207",
                &["Sub 207"],
            );
            let sub = grupo[1].id.clone();

            // Conflicto real: la subtarea y su padre cambian el mismo archivo.
            let tomadas = tomar_en(&env.estado_a, &sub).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_sub = tomadas[1].rama_asociada.clone().unwrap();
            env.commit_real("c207.txt", "base", "Sub 207: crea c207");
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            env.commit_real("c207.txt", "padre", "Padre 207: cambia c207");
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_sub).unwrap();
            cambiar_estado_en(&env.estado_a, &sub, EstadoTarea::EnRevision).unwrap();
            let conflicto = autorizar_merge_en(&env.estado_a, &sub)
                .unwrap()
                .conflicto
                .expect("debía haber conflicto");
            assert_eq!(conflicto.destino, rama_padre);

            // 1) Con un cambio sin check-in en la rama de la subtarea: no cambia de rama.
            let pendiente = env.ws_ruta.join("pendiente207.txt");
            std::fs::write(&pendiente, "sin check-in").unwrap();
            Comando::cm()
                .arg("add")
                .arg(pendiente.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let err =
                preparar_resolucion_conflicto_en(&env.estado_a, &conflicto.destino).unwrap_err();
            assert!(err.to_string().contains("sin enviar"), "{err}");
            assert_eq!(
                rama_actual_workspace(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .rama,
                rama_sub
            );
            Comando::cm()
                .args(["undo"])
                .arg(pendiente.to_string_lossy().as_ref())
                .en(&env.ws_ruta)
                .exigir_exito(&env.estado_a)
                .unwrap();
            let _ = std::fs::remove_file(&pendiente);

            // 2) Sin cambios: el workspace queda en la rama destino; repetirlo no toca nada.
            let listo =
                preparar_resolucion_conflicto_en(&env.estado_a, &conflicto.destino).unwrap();
            assert_eq!(listo.rama_actual, rama_padre);
            assert_eq!(
                rama_actual_workspace(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .rama,
                rama_padre
            );
            let otra_vez =
                preparar_resolucion_conflicto_en(&env.estado_a, &conflicto.destino).unwrap();
            assert_eq!(otra_vez.rama_actual, rama_padre);

            // 3) Fuera de /main/dev se rechaza.
            assert!(preparar_resolucion_conflicto_en(&env.estado_a, "/main").is_err());
            assert!(preparar_resolucion_conflicto_en(&env.estado_a, "/otra").is_err());
        });
    }

    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_revision_autorizar_merge_y_rechazar() {
        use crate::cm::lectura::rama_actual_workspace;
        use crate::cm::Comando;
        use crate::comandos::tareas::{
            asignar_revision_en, autorizar_merge_en, cambiar_estado_en, rechazar_revision_en,
            tomar_en,
        };
        use crate::ramas;

        correr_entorno_real("107", |env| {
            let admin_email = env.admin_fila.email.clone();
            env.crear_usuario(DEV, Rol::Desarrollador);
            let grupo = env.crear_con_subtareas(
                &admin_email,
                Rol::Administrador,
                "Padre 107",
                &["Sub A 107", "Sub B 107"],
            );
            let padre_id = grupo[0].id.clone();
            let sub_a = grupo[1].id.clone();
            let sub_b = grupo[2].id.clone();
            let general = env
                .crear_tarea(&admin_email, Rol::Administrador, "General 107")
                .id;

            // 1) Tareas pequeñas: Sub A con un check-in real va a revisión, se elige revisor y
            //    se autoriza: merge por la API hacia la rama del padre, sin tocar el workspace.
            let tomadas = tomar_en(&env.estado_a, &sub_a).unwrap();
            env.registrar_ramas_de(&tomadas);
            let rama_padre = tomadas[0].rama_asociada.clone().unwrap();
            let rama_a = tomadas[1].rama_asociada.clone().unwrap();
            env.commit_real("a107.txt", "trabajo de A", "Sub A 107: archivo");
            cambiar_estado_en(&env.estado_a, &sub_a, EstadoTarea::EnRevision).unwrap();

            let con_revisor = asignar_revision_en(&env.estado_a, &sub_a, &admin_email).unwrap();
            assert_eq!(
                con_revisor.lider_revision_asignado.as_deref(),
                Some(admin_email.as_str())
            );

            let r = autorizar_merge_en(&env.estado_a, &sub_a).unwrap();
            assert!(r.conflicto.is_none(), "{:?}", r.conflicto);
            let sub_a_final = r.tareas.iter().find(|t| t.id == sub_a).unwrap();
            assert_eq!(sub_a_final.estado, EstadoTarea::Terminada);
            assert!(sub_a_final.fecha_completada.is_some());
            let link = Comando::cm()
                .args(["find", "merge"])
                .arg(format!(
                    "where srcbranch='br:{rama_a}' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={type} {dstbranch}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap();
            assert!(
                link.contains(&format!("merge br:{rama_padre}")),
                "sin merge link: {link}"
            );
            assert_eq!(
                rama_actual_workspace(&env.estado_a, &env.ws_ruta)
                    .unwrap()
                    .rama,
                rama_a,
                "el merge fue del lado del servidor: el workspace no se movió"
            );
            assert!(autorizar_merge_en(&env.estado_a, &sub_a)
                .unwrap_err()
                .to_string()
                .contains("ya está terminada"));

            // 2) Conflicto: Sub B y la rama del padre cambian el mismo archivo. El reporte lo
            //    detecta, no se intenta el merge y la tarea sigue en revisión.
            let tomadas_b = tomar_en(&env.estado_a, &sub_b).unwrap();
            env.registrar_ramas_de(&tomadas_b);
            env.commit_real("a107.txt", "version de B", "Sub B 107: cambia a107");
            ramas::cambiar_a_rama(&env.estado_a, &env.ws_ruta, &rama_padre).unwrap();
            env.commit_real("a107.txt", "version del padre", "Padre 107: cambia a107");
            cambiar_estado_en(&env.estado_a, &sub_b, EstadoTarea::EnRevision).unwrap();

            let r = autorizar_merge_en(&env.estado_a, &sub_b).unwrap();
            let conflicto = r.conflicto.expect("debía haber conflicto");
            assert_eq!(conflicto.archivos, vec!["/a107.txt".to_string()]);
            assert_eq!(conflicto.destino, rama_padre);
            assert_eq!(
                r.tareas.iter().find(|t| t.id == sub_b).unwrap().estado,
                EstadoTarea::EnRevision
            );

            //    Se manda a corregir: rechazar con motivo → en producción + notificación.
            let tareas = rechazar_revision_en(
                &env.estado_a,
                &sub_b,
                "fallo el merge por conflicto en a107.txt",
            )
            .unwrap();
            let sub_b_final = tareas.iter().find(|t| t.id == sub_b).unwrap();
            assert_eq!(sub_b_final.estado, EstadoTarea::EnProduccion);
            assert!(sub_b_final
                .motivo_rechazo
                .as_deref()
                .unwrap()
                .contains("conflicto"));
            //    Un Desarrollador que no tiene a cargo el padre no puede autorizar.
            let dev = AutorTarea {
                email: DEV,
                rol: Rol::Desarrollador,
            };
            env.estado_a
                .con_db(|db| {
                    assert_eq!(
                        plan_de_autorizacion(db.conexion(), &dev, &sub_b)
                            .unwrap_err()
                            .codigo(),
                        "sin_permiso"
                    );
                    Ok(())
                })
                .unwrap();

            // 3) Tareas grandes, merge directo: el Administrador trabaja su propia tarea
            //    general en producción y la autoriza sin pasar por revisión → merge a /main/dev.
            let tomada = tomar_en(&env.estado_a, &general).unwrap();
            env.registrar_ramas_de(&tomada);
            env.commit_real("g107.txt", "general", "General 107: archivo");
            cambiar_estado_en(&env.estado_a, &general, EstadoTarea::EnProduccion).unwrap();
            let r = autorizar_merge_en(&env.estado_a, &general).unwrap();
            assert!(r.conflicto.is_none(), "{:?}", r.conflicto);
            assert_eq!(
                r.tareas.iter().find(|t| t.id == general).unwrap().estado,
                EstadoTarea::Terminada
            );
            let en_dev = Comando::cm()
                .args(["find", "changeset"])
                .arg(format!(
                    "where branch='/main/dev' on repository '{}'",
                    env.repo_cm
                ))
                .args(["--format={changesetid} {comment}", "--nototal"])
                .exigir_exito(&env.estado_a)
                .unwrap();
            let ultimo = en_dev
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap()
                .to_string();
            assert!(ultimo.contains("General 107"), "{ultimo}");
            //    Se borra ese changeset de /main/dev para dejar el repo como estaba (se puede
            //    porque el workspace sigue en la rama de la tarea, no en /main/dev).
            let cs = ultimo.split_whitespace().next().unwrap();
            Comando::cm()
                .args(["changeset", "delete"])
                .arg(format!("cs:{cs}@{}", env.repo_cm))
                .exigir_exito(&env.estado_a)
                .unwrap();

            // 4) Máquina B sincroniza por OneDrive y queda igual.
            env.sincronizar_b();
            for id in [&padre_id, &sub_a, &sub_b, &general] {
                let a = env
                    .estado_a
                    .con_db(|db| db_tareas::obtener(db.conexion(), id))
                    .unwrap();
                let b = db_tareas::obtener(env.db_b.conexion(), id).unwrap();
                assert_eq!(a.estado, b.estado, "{id}");
                assert_eq!(a.motivo_rechazo, b.motivo_rechazo, "{id}");
                assert_eq!(a.lider_revision_asignado, b.lider_revision_asignado, "{id}");
            }
            let en_b = notificaciones::de_usuario(env.db_b.conexion(), &admin_email).unwrap();
            assert!(en_b
                .iter()
                .any(|n| n.tipo == TipoNotificacion::RevisionAsignada));
            assert!(en_b
                .iter()
                .any(|n| n.tipo == TipoNotificacion::TareaRechazada));
        });
    }
}
