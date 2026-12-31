//! Avisos de Windows (#334): qué avisar, a quién y a dónde lleva el clic. Las preferencias son de cada
//! equipo (`avisos.json` en la carpeta de ajustes), no del proyecto.
//!
//! Lo nuevo se detecta por orden de llegada a la base local (`rowid`), no por fecha: un cambio hecho sin
//! internet puede llegar después con una hora vieja. La primera vez en un proyecto solo se toma el punto
//! de partida: el historial no se avisa.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, Timelike, Weekday};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::{notificaciones::Notificacion, sprints, tareas as db_tareas, usuarios};
use crate::error::{Error, Resultado};
use crate::modelo::{normalizar_email, EstadoTarea, Rol, TipoNotificacion};

pub mod windows;

const ARCHIVO: &str = "avisos.json";
const ARCHIVO_MARCAS: &str = "avisos_vistos.json";
/// Con más avisos juntos que estos sale uno solo con el total.
const MAX_SUELTOS: usize = 3;
const HORA_RESUMEN: u32 = 9;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferencias {
    /// La persona ya respondió si quiere avisos.
    pub preguntado: bool,
    pub activos: bool,
    /// Categorías apagadas. Una categoría nueva sale encendida.
    pub apagadas: BTreeSet<String>,
    /// Seguir avisando con la ventana cerrada.
    pub segundo_plano: bool,
    pub abrir_con_windows: bool,
    /// Mensajes y comentarios sin su texto.
    pub ocultar_texto: bool,
    pub descanso: bool,
    /// `HH:MM`, hora local.
    pub descanso_desde: String,
    pub descanso_hasta: String,
}

impl Default for Preferencias {
    fn default() -> Self {
        Self {
            preguntado: false,
            activos: false,
            apagadas: BTreeSet::new(),
            segundo_plano: false,
            abrir_con_windows: false,
            ocultar_texto: false,
            descanso: false,
            descanso_desde: "22:00".into(),
            descanso_hasta: "07:00".into(),
        }
    }
}

fn hora(texto: &str) -> Resultado<NaiveTime> {
    NaiveTime::parse_from_str(texto.trim(), "%H:%M")
        .map_err(|_| Error::Validacion(format!("La hora \"{texto}\" no es válida")))
}

impl Preferencias {
    pub fn validar(mut self) -> Resultado<Self> {
        hora(&self.descanso_desde)?;
        hora(&self.descanso_hasta)?;
        self.segundo_plano &= self.activos;
        // Arrancar con Windows solo sirve para quedarse escuchando.
        self.abrir_con_windows &= self.segundo_plano;
        Ok(self)
    }

    /// Dentro del horario de descanso (puede cruzar la medianoche).
    pub fn descansando(&self, ahora: NaiveTime) -> bool {
        let (true, Ok(desde), Ok(hasta)) = (
            self.descanso,
            hora(&self.descanso_desde),
            hora(&self.descanso_hasta),
        ) else {
            return false;
        };
        if desde <= hasta {
            ahora >= desde && ahora < hasta
        } else {
            ahora >= desde || ahora < hasta
        }
    }
}

fn leer_json<T: Default + for<'de> Deserialize<'de>>(ruta: &Path) -> T {
    std::fs::read(ruta)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn escribir_json<T: Serialize>(carpeta: &Path, archivo: &str, valor: &T) -> Resultado<()> {
    let guardar = || -> std::io::Result<()> {
        std::fs::create_dir_all(carpeta)?;
        // Se escribe aparte y se reemplaza: un corte a la mitad no deja el archivo dañado.
        let temporal = carpeta.join(format!("{archivo}.tmp"));
        std::fs::write(&temporal, serde_json::to_vec_pretty(valor)?)?;
        std::fs::rename(temporal, carpeta.join(archivo))
    };
    guardar().map_err(|e| Error::Archivos(e.to_string()))
}

pub fn leer(carpeta: &Path) -> Preferencias {
    leer_json(&carpeta.join(ARCHIVO))
}

pub fn escribir(carpeta: &Path, p: &Preferencias) -> Resultado<()> {
    escribir_json(carpeta, ARCHIVO, p)
}

/// Hasta dónde se avisó en un proyecto con una cuenta.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marcas {
    pub notificacion: Option<i64>,
    pub mensaje: Option<i64>,
    /// Quiénes estaban en el equipo.
    pub equipo: Option<BTreeSet<String>>,
    /// Solicitudes de acceso y fechas límite ya avisadas.
    pub solicitudes: BTreeSet<String>,
    pub fechas: BTreeSet<String>,
    /// Semana del último resumen (`2026-W53`).
    pub semana: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Vistos {
    pub version: Option<String>,
    pub proyectos: BTreeMap<String, Marcas>,
}

pub fn leer_vistos(carpeta: &Path) -> Vistos {
    leer_json(&carpeta.join(ARCHIVO_MARCAS))
}

pub fn escribir_vistos(carpeta: &Path, v: &Vistos) -> Resultado<()> {
    escribir_json(carpeta, ARCHIVO_MARCAS, v)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Aviso {
    pub categoria: &'static str,
    pub titulo: String,
    pub cuerpo: String,
    pub destino: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Categoria {
    pub id: &'static str,
    pub titulo: &'static str,
    pub detalle: &'static str,
}

/// Las categorías que puede recibir alguien con `rol`: a quien no puede aprobar no se le ofrece ese aviso.
pub fn categorias(rol: Rol) -> Vec<Categoria> {
    let lidera = rol.es_lider_o_admin();
    let todas: [(bool, &str, &str, &str); 14] = [
        (
            true,
            "asignada",
            "Me asignaron algo",
            "Una tarea o una revisión a tu nombre",
        ),
        (
            true,
            "chat",
            "Me escribieron en el chat",
            "Grupos y privados que no tengas silenciados",
        ),
        (
            lidera,
            "aprobar",
            "Hay algo por aprobar",
            "Tareas nuevas y ediciones que esperan tu visto bueno",
        ),
        (
            lidera,
            "solicitudes",
            "Alguien pide entrar",
            "Solicitudes de acceso al proyecto",
        ),
        (
            rol != Rol::ColaboradorExterno,
            "revisar",
            "Una tarea está lista para revisar",
            if lidera {
                "Tareas del equipo que pasan a revisión"
            } else {
                "Subtareas de las tareas generales a tu cargo"
            },
        ),
        (
            true,
            "resultado",
            "Aprobaron o rechazaron mi trabajo",
            "Y cuando te mueven cambios a tu rama",
        ),
        (
            true,
            "mis_tareas",
            "Cambios en las tareas que creé",
            "Te advirtieron algo o la eliminaron",
        ),
        (
            true,
            "comentarios",
            "Comentaron en mi tarea",
            "En las que creaste o tienes a tu cargo",
        ),
        (
            lidera,
            "reabierta",
            "Reabrieron una tarea",
            "Una tarea terminada volvió a revisión",
        ),
        (
            true,
            "fechas",
            "Se acerca una fecha",
            "Tus tareas y sprints que terminan hoy o mañana, y tareas sin movimiento",
        ),
        (
            true,
            "entro",
            "Alguien nuevo en el equipo",
            "Cuando entra una persona al proyecto",
        ),
        (
            true,
            "semanal",
            "Resumen de la semana",
            "Los lunes, cómo avanzó el proyecto",
        ),
        (
            rol == Rol::Administrador,
            "base_datos",
            "Problema con la base de datos",
            "Alguien del equipo lo reportó",
        ),
        (
            true,
            "version",
            "Versión nueva de BranchBoard",
            "Cuando hay una para instalar",
        ),
    ];
    todas
        .into_iter()
        .filter(|(puede, ..)| *puede)
        .map(|(_, id, titulo, detalle)| Categoria {
            id,
            titulo,
            detalle,
        })
        .collect()
}

fn destino_tarea(id: &str) -> String {
    format!("tarea/{id}")
}

fn destino_chat(conversacion: &str) -> String {
    format!("chat/{}", URL_SAFE_NO_PAD.encode(conversacion))
}

/// Ruta que entiende la interfaz para un enlace de aviso. Cualquier programa o página puede abrir un
/// enlace `branchboard://`, así que solo se aceptan destinos conocidos y nunca se ejecuta nada.
pub fn destino_valido(enlace: &str) -> Option<String> {
    let enlace = enlace.trim().trim_matches('/');
    match enlace.split_once('/') {
        None => [
            "inicio",
            "usuarios",
            "pendientes",
            "revision",
            "avance",
            "papelera",
            "ajustes",
        ]
        .contains(&enlace)
        .then(|| enlace.to_string()),
        Some(("tarea", id))
            if (1..=60).contains(&id.len())
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) =>
        {
            Some(enlace.to_string())
        }
        Some(("chat", codigo)) if codigo.len() <= 400 => {
            let id = String::from_utf8(URL_SAFE_NO_PAD.decode(codigo).ok()?).ok()?;
            (!id.is_empty() && !id.chars().any(char::is_control)).then(|| format!("chat/{id}"))
        }
        _ => None,
    }
}

/// Categoría y destino de una notificación de la campana.
fn clasificar(n: &Notificacion) -> (&'static str, String) {
    let tarea = |alterno: &str| {
        n.tarea_id
            .as_deref()
            .map_or_else(|| alterno.to_string(), destino_tarea)
    };
    match n.tipo {
        TipoNotificacion::AprobacionTarea | TipoNotificacion::EdicionPendiente => {
            ("aprobar", "pendientes".into())
        }
        TipoNotificacion::TareaARevision => ("revisar", "revision".into()),
        TipoNotificacion::RevisionAsignada => ("asignada", "revision".into()),
        TipoNotificacion::TareaAsignada => ("asignada", tarea("inicio")),
        TipoNotificacion::TareaRechazada
        | TipoNotificacion::EditadaAprobada
        | TipoNotificacion::MoverCambios => ("resultado", tarea("inicio")),
        TipoNotificacion::Advertencia => ("mis_tareas", "pendientes".into()),
        TipoNotificacion::TareaEliminada => ("mis_tareas", "papelera".into()),
        TipoNotificacion::TareaReabierta => ("reabierta", "revision".into()),
        TipoNotificacion::Inactividad => ("fechas", tarea("inicio")),
        TipoNotificacion::AccionBd => ("base_datos", "ajustes".into()),
        // Un mensaje con tarea es un comentario; sin tarea, el aviso suelto de un compañero.
        TipoNotificacion::Mensaje if n.tarea_id.is_some() => ("comentarios", tarea("inicio")),
        TipoNotificacion::Mensaje => ("chat", "inicio".into()),
    }
}

/// Desde dónde seguir. `None` (primera vez) o una base restaurada con menos filas: desde el final.
fn punto(marca: Option<i64>, ultima: i64) -> i64 {
    marca.map_or(ultima, |m| m.min(ultima))
}

fn de_campana(c: &Connection, yo: &str, marcas: &mut Marcas) -> Resultado<Vec<Aviso>> {
    let ultima: i64 = c.query_row(
        "SELECT coalesce(max(rowid), 0) FROM notificaciones",
        [],
        |f| f.get(0),
    )?;
    let desde = punto(marcas.notificacion, ultima);
    marcas.notificacion = Some(ultima);
    let mut consulta = c.prepare(
        "SELECT id FROM notificaciones WHERE rowid > ?1 AND rowid <= ?2 AND para = ?3 AND leida = 0 ORDER BY rowid",
    )?;
    let ids: Vec<String> = consulta
        .query_map(params![desde, ultima, yo], |f| f.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut avisos = Vec::new();
    for id in ids {
        if let Some(n) = crate::db::notificaciones::buscar(c, &id)? {
            let (categoria, destino) = clasificar(&n);
            avisos.push(Aviso {
                categoria,
                titulo: n.titulo,
                cuerpo: n.cuerpo,
                destino,
            });
        }
    }
    Ok(avisos)
}

fn nombre_de(c: &Connection, correo: &str) -> Resultado<String> {
    Ok(usuarios::buscar(c, correo)?
        .map(|u| u.nombre.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Un compañero".into()))
}

/// Un aviso por conversación, con el último mensaje.
fn de_chat(
    c: &Connection,
    yo: &str,
    marcas: &mut Marcas,
    ahora_iso: &str,
    ocultar: bool,
) -> Resultado<Vec<Aviso>> {
    let ultima = crate::chat::ultima_fila(c)?;
    let desde = punto(marcas.mensaje, ultima);
    marcas.mensaje = Some(ultima);
    let mut por_conversacion: Vec<(String, usize, crate::chat::AvisoChat)> = Vec::new();
    for m in crate::chat::mensajes_para_avisar(c, yo, desde, ahora_iso)? {
        match por_conversacion
            .iter_mut()
            .find(|(id, ..)| *id == m.conversacion)
        {
            Some((_, n, ultimo)) => {
                *n += 1;
                let mencion = ultimo.me_mencionan || m.me_mencionan;
                *ultimo = m;
                ultimo.me_mencionan = mencion;
            }
            None => por_conversacion.push((m.conversacion.clone(), 1, m)),
        }
    }
    por_conversacion
        .into_iter()
        .map(|(id, n, m)| {
            let quien = nombre_de(c, &m.de)?;
            let privado = id.contains('@');
            let mut titulo = match (m.me_mencionan, privado) {
                (true, false) => format!("{quien} te mencionó en {}", m.titulo_conversacion),
                (_, true) => format!("{quien} te escribió"),
                _ => format!("{quien} en {}", m.titulo_conversacion),
            };
            if n > 1 {
                titulo.push_str(&format!(" ({n} mensajes)"));
            }
            Ok(Aviso {
                categoria: "chat",
                titulo,
                cuerpo: if ocultar { String::new() } else { m.texto },
                destino: destino_chat(&id),
            })
        })
        .collect()
}

/// Tareas propias y sprints que terminan hoy o mañana: uno por cada día.
fn de_fechas(
    c: &Connection,
    yo: &str,
    marcas: &mut Marcas,
    hoy: NaiveDate,
) -> Resultado<Vec<Aviso>> {
    let dias = [
        (hoy.to_string(), "hoy"),
        ((hoy + Duration::days(1)).to_string(), "mañana"),
    ];
    let cuando = |fecha: &Option<String>| {
        fecha
            .as_deref()
            .and_then(|f| dias.iter().find(|(d, _)| d == f))
            .map(|(_, texto)| *texto)
    };
    // Lo de días pasados ya no se repite: se olvida para que la lista no crezca.
    marcas.fechas.retain(|m| m.starts_with(&dias[0].0));
    let mut avisos = Vec::new();
    for t in db_tareas::listar(c)? {
        let mia = t.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(yo);
        if !mia
            || t.eliminada
            || matches!(t.estado, EstadoTarea::Terminada | EstadoTarea::EnRevision)
        {
            continue;
        }
        if let Some(texto) = cuando(&t.fecha_limite) {
            if marcas.fechas.insert(format!("{}|{}", dias[0].0, t.id)) {
                avisos.push(Aviso {
                    categoria: "fechas",
                    titulo: format!("{} termina {texto}", t.id),
                    cuerpo: t.titulo,
                    destino: destino_tarea(&t.id),
                });
            }
        }
    }
    for s in sprints::listar(c)?.into_iter().filter(|s| !s.cerrado) {
        if let Some(texto) = cuando(&s.fecha_fin) {
            if marcas.fechas.insert(format!("{}|{}", dias[0].0, s.id)) {
                avisos.push(Aviso {
                    categoria: "fechas",
                    titulo: format!("El sprint {} termina {texto}", s.nombre),
                    cuerpo: "Mira cuánto falta en Avance.".into(),
                    destino: "avance".into(),
                });
            }
        }
    }
    Ok(avisos)
}

/// El primer momento de la semana en que la app está atenta, desde el lunes a las 9.
fn de_semana(
    c: &Connection,
    yo: &str,
    rol: Rol,
    marcas: &mut Marcas,
    ahora: DateTime<Local>,
) -> Resultado<Option<Aviso>> {
    let s = ahora.iso_week();
    let semana = format!("{}-W{:02}", s.year(), s.week());
    if marcas.semana.as_deref() == Some(semana.as_str()) {
        return Ok(None);
    }
    let primera_vez = marcas.semana.is_none();
    if !primera_vez && ahora.weekday() == Weekday::Mon && ahora.hour() < HORA_RESUMEN {
        return Ok(None);
    }
    marcas.semana = Some(semana);
    if primera_vez {
        return Ok(None);
    }
    let hoy = ahora.date_naive();
    let lunes = hoy - Duration::days(i64::from(hoy.weekday().num_days_from_monday()));
    let (desde, hasta) = ((lunes - Duration::days(7)).to_string(), lunes.to_string());
    let tareas: Vec<_> = db_tareas::listar(c)?
        .into_iter()
        .filter(|t| !t.eliminada)
        .collect();
    if tareas.is_empty() {
        return Ok(None);
    }
    // Un Desarrollador solo ve sus tareas: su cuenta es la de su trabajo, con el total del proyecto.
    let solo_mias = rol == Rol::Desarrollador;
    let hechas = tareas
        .iter()
        .filter(|t| t.estado == EstadoTarea::Terminada)
        .filter(|t| {
            !solo_mias || t.asignado_a.as_deref().map(normalizar_email).as_deref() == Some(yo)
        })
        .filter(|t| {
            t.fecha_completada
                .as_deref()
                .is_some_and(|f| f >= desde.as_str() && f < hasta.as_str())
        })
        .count();
    let terminadas = tareas
        .iter()
        .filter(|t| t.estado == EstadoTarea::Terminada)
        .count();
    let logro = match (solo_mias, hechas) {
        (true, 0) => "No terminaste tareas la semana pasada".into(),
        (true, 1) => "Terminaste 1 tarea la semana pasada".into(),
        (true, n) => format!("Terminaste {n} tareas la semana pasada"),
        (false, 0) => "No se terminaron tareas la semana pasada".into(),
        (false, 1) => "Se terminó 1 tarea la semana pasada".into(),
        (false, n) => format!("Se terminaron {n} tareas la semana pasada"),
    };
    Ok(Some(Aviso {
        categoria: "semanal",
        titulo: "Resumen de la semana".into(),
        cuerpo: format!(
            "{logro}. El proyecto va en {} de {} ({} %).",
            terminadas,
            tareas.len(),
            terminadas * 100 / tareas.len()
        ),
        destino: "avance".into(),
    }))
}

/// Lo nuevo de la base local para `yo`. Mueve `marcas` también para lo que está apagado: al encender una
/// categoría no sale de golpe lo viejo.
pub fn recolectar(
    c: &Connection,
    yo: &str,
    rol: Rol,
    p: &Preferencias,
    marcas: &mut Marcas,
    ahora: DateTime<Local>,
) -> Resultado<Vec<Aviso>> {
    let yo = normalizar_email(yo);
    let ahora_iso = ahora
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut avisos = de_campana(c, &yo, marcas)?;
    avisos.extend(de_chat(c, &yo, marcas, &ahora_iso, p.ocultar_texto)?);
    avisos.extend(de_fechas(c, &yo, marcas, ahora.date_naive())?);
    avisos.extend(de_semana(c, &yo, rol, marcas, ahora)?);
    if p.ocultar_texto {
        for a in &mut avisos {
            if a.categoria == "comentarios" {
                a.cuerpo.clear();
            }
        }
    }
    Ok(filtrar(avisos, rol, p))
}

/// Deja las categorías encendidas que `rol` puede recibir.
pub fn filtrar(avisos: Vec<Aviso>, rol: Rol, p: &Preferencias) -> Vec<Aviso> {
    let puede: BTreeSet<_> = categorias(rol).into_iter().map(|c| c.id).collect();
    avisos
        .into_iter()
        .filter(|a| puede.contains(a.categoria) && !p.apagadas.contains(a.categoria))
        .collect()
}

/// Personas que no estaban en `marcas`. `equipo`: identificador y nombre, sin invitados ni uno mismo.
pub fn de_equipo(equipo: &[(String, String)], marcas: &mut Marcas) -> Vec<Aviso> {
    let ahora: BTreeSet<String> = equipo.iter().map(|(id, _)| id.clone()).collect();
    let antes = marcas.equipo.replace(ahora);
    let Some(antes) = antes else {
        return Vec::new();
    };
    equipo
        .iter()
        .filter(|(id, _)| !antes.contains(id))
        .map(|(_, nombre)| Aviso {
            categoria: "entro",
            titulo: format!("{nombre} entró al proyecto"),
            cuerpo: "Ya está en el equipo.".into(),
            destino: "usuarios".into(),
        })
        .collect()
}

/// Solicitudes de acceso sin avisar. `solicitudes`: identificador y quién pide.
pub fn de_solicitudes(solicitudes: &[(String, String)], marcas: &mut Marcas) -> Vec<Aviso> {
    let vigentes: BTreeSet<String> = solicitudes.iter().map(|(id, _)| id.clone()).collect();
    let antes = std::mem::replace(&mut marcas.solicitudes, vigentes);
    solicitudes
        .iter()
        .filter(|(id, _)| !antes.contains(id))
        .map(|(_, quien)| Aviso {
            categoria: "solicitudes",
            titulo: "Alguien pide entrar al proyecto".into(),
            cuerpo: format!("{quien} espera tu aprobación."),
            destino: "usuarios".into(),
        })
        .collect()
}

/// Varios juntos salen como uno solo.
pub fn agrupar(avisos: Vec<Aviso>) -> Vec<Aviso> {
    if avisos.len() <= MAX_SUELTOS {
        return avisos;
    }
    let titulos: Vec<_> = avisos.iter().take(3).map(|a| a.titulo.as_str()).collect();
    vec![Aviso {
        categoria: "varios",
        titulo: format!("Tienes {} novedades", avisos.len()),
        cuerpo: format!("{}…", titulos.join(" · ")),
        destino: "inicio".into(),
    }]
}

/// Clave del proyecto abierto y la cuenta en [`Vistos`].
pub fn clave(c: &Connection, yo: &str) -> Resultado<String> {
    let proyecto: Option<String> = c
        .query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'main'",
            [],
            |f| f.get(0),
        )
        .optional()?;
    Ok(format!(
        "{}|{}",
        proyecto.unwrap_or_default(),
        normalizar_email(yo)
    ))
}

#[cfg(test)]
mod tests;
