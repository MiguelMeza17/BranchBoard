//! Datos para las gráficas de Avance: Sprint (burndown + proyección),
//! Backlog (restantes por día + ritmo de 4 semanas + cierre estimado) y General
//! (todas las tareas que están en algún sprint o backlog) (issue #115).
//!
//! Todo se calcula en SQLite con `fecha_creacion` y `fecha_completada`, sin `cm`.

use chrono::{Days, NaiveDate};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db::sprints as db_sprints;
use crate::db::tareas::{self as db_tareas, Tarea};
use crate::error::{Error, Resultado};
use crate::sprints::sumar_dias;

const VENTANA_RITMO_DIAS: u64 = 28;
/// Con menos de una semana de datos se divide igual entre 7: un solo día no dispara el ritmo.
const VENTANA_MINIMA_DIAS: f64 = 7.0;
const MAX_PROYECCION_BACKLOG: f64 = 365.0;

// Estimación de cierre de sprints, backlogs y General. **Mismas reglas en `frontend/src/lib/estimacion.ts`**.
/// Ritmo típico sin nada terminado: 2 tareas por semana por persona con tareas.
const POR_PERSONA_AL_DIA: f64 = 2.0 / 7.0;
/// Un cierre de hace estos días pesa la mitad que uno de hoy.
const MITAD_DIAS: f64 = 7.0;
/// Días de ritmo típico que se suman al de todo el recorrido.
const TIPICO_DIAS: f64 = 14.0;
/// Cuánto pesa el ritmo de todo el recorrido frente al reciente cuando hay pocos datos.
const MEZCLA_DIAS: f64 = 14.0;

/// Fecha estimada de un sprint abierto con tareas por terminar, con las reglas de `estimar_dias`.
/// `dia_cierre_x`: días desde `fecha_inicio`. `tiene_avance = false`: aún no terminan nada y es aproximada.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProyeccionSprint {
    pub dia_cierre_x: u32,
    pub fecha_cierre_estimada: String,
    pub a_tiempo: bool,
    pub tiene_avance: bool,
}

/// Datos de la gráfica de Avance para un sprint (`con_fecha = true`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvanceSprint {
    pub sprint_id: String,
    pub nombre: String,
    pub cerrado: bool,
    pub por_empezar: bool,
    pub total_tareas: usize,
    pub terminadas: usize,
    pub restantes_actuales: usize,
    /// Todos los días calendario desde `fecha_inicio` hasta `fecha_fin`, o hasta hoy o el cierre si se pasó.
    pub dias: Vec<String>,
    /// Tareas restantes por cada día transcurrido (vacío si `por_empezar`).
    pub restantes_por_dia: Vec<usize>,
    pub proyeccion: Option<ProyeccionSprint>,
}

/// Ritmo y flujo semanal medidos en las últimas 4 semanas (`28` días).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RitmoBacklog {
    pub entraron_4_semanas: usize,
    pub salieron_4_semanas: usize,
    pub entran_por_semana: f64,
    pub salen_por_semana: f64,
    pub creciendo: bool,
}

/// Datos de la gráfica de Avance para un backlog (`con_fecha = false`) o para la
/// vista `"General"` (todas las tareas en algún sprint o backlog).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvanceBacklog {
    pub id: String,
    pub nombre: String,
    pub es_general: bool,
    pub total_tareas: usize,
    pub terminadas: usize,
    pub restantes_actuales: usize,
    pub terminado: bool,
    pub fecha_ultimo_cierre: Option<String>,
    pub dias: Vec<String>,
    pub restantes_por_dia: Vec<usize>,
    pub ritmo: RitmoBacklog,
    pub dias_faltan_estimados: Option<u32>,
    pub fecha_cierre_estimada: Option<String>,
    /// Todavía no hay nada terminado: la fecha sale de un ritmo típico, no del equipo.
    pub estimacion_inicial: bool,
}

fn parsear_fecha(fecha: &str) -> Resultado<NaiveDate> {
    NaiveDate::parse_from_str(fecha.trim(), "%Y-%m-%d")
        .map_err(|_| Error::Validacion(format!("Fecha no válida: {fecha}")))
}

fn listar_dias(inicio: &str, fin: &str) -> Resultado<Vec<String>> {
    let mut cur = parsear_fecha(inicio)?;
    let end = parsear_fecha(fin)?;
    let mut dias = Vec::new();
    while cur <= end {
        dias.push(cur.format("%Y-%m-%d").to_string());
        let Some(sig) = cur.checked_add_days(Days::new(1)) else {
            break;
        };
        cur = sig;
    }
    Ok(dias)
}

fn restar_dias(fecha: &str, dias: u64) -> Resultado<String> {
    let base = parsear_fecha(fecha)?;
    let res = base
        .checked_sub_days(Days::new(dias))
        .ok_or_else(|| Error::Validacion("Fecha fuera de rango".into()))?;
    Ok(res.format("%Y-%m-%d").to_string())
}

fn proyectar_sprint(
    tareas: &[Tarea],
    inicio: &str,
    fin: &str,
    hoy: &str,
) -> Resultado<Option<ProyeccionSprint>> {
    let faltan = estimar_dias(tareas, hoy)?;
    if faltan == 0 {
        return Ok(None);
    }
    // Sale de hoy, o del primer día si el sprint no ha empezado.
    let desde = (parsear_fecha(hoy)? - parsear_fecha(inicio)?)
        .num_days()
        .max(0) as u32;
    let dia_cierre_x = desde + faltan;
    let fecha_cierre_estimada = sumar_dias(inicio, dia_cierre_x)?;
    Ok(Some(ProyeccionSprint {
        dia_cierre_x,
        a_tiempo: fecha_cierre_estimada.as_str() <= fin,
        fecha_cierre_estimada,
        tiene_avance: tareas
            .iter()
            .any(|t| t.fecha_completada.as_deref().is_some_and(|fc| fc <= hoy)),
    }))
}

/// Calcula los datos de la gráfica de Avance de un sprint (`con_fecha = true`, #115).
/// Si el sprint ya está cerrado usa la copia guardada al cierre (`reportes_sprint`).
pub fn datos_sprint(c: &Connection, sprint_id: &str, hoy: &str) -> Resultado<AvanceSprint> {
    let sprint = db_sprints::obtener(c, sprint_id.trim())?;
    if !sprint.con_fecha {
        return Err(Error::Validacion(format!(
            "{} es un backlog, no un sprint con fecha",
            sprint.id
        )));
    }
    let Some(ref fecha_fin) = sprint.fecha_fin else {
        return Err(Error::Validacion(format!(
            "El sprint {} no tiene fecha de fin",
            sprint.id
        )));
    };

    let tareas: Vec<Tarea> = if sprint.cerrado {
        if let Some(rep) = db_sprints::ultimo_reporte(c, &sprint.id)? {
            rep.tareas
        } else {
            db_tareas::listar(c)?
                .into_iter()
                .filter(|t| !t.eliminada && t.sprint_id.as_deref() == Some(sprint.id.as_str()))
                .collect()
        }
    } else {
        db_tareas::listar(c)?
            .into_iter()
            .filter(|t| !t.eliminada && t.sprint_id.as_deref() == Some(sprint.id.as_str()))
            .collect()
    };

    let tope = if sprint.cerrado {
        sprint.fecha_cierre_real.as_deref().unwrap_or(hoy)
    } else {
        hoy
    };
    // Si se pasó de la fecha de fin, cuenta lo terminado hasta hoy o hasta que se cerró.
    let dias = listar_dias(&sprint.fecha_inicio, tope.max(fecha_fin.as_str()))?;
    let total_tareas = tareas.len();
    let por_empezar = !sprint.cerrado && tope < sprint.fecha_inicio.as_str();
    let n_puntos = if por_empezar {
        0
    } else {
        dias.iter().filter(|d| d.as_str() <= tope).count()
    };

    let restantes_por_dia: Vec<usize> = dias
        .iter()
        .take(n_puntos)
        .map(|dia| {
            let hechas = tareas
                .iter()
                .filter(|t| {
                    t.fecha_completada
                        .as_deref()
                        .is_some_and(|fc| fc <= dia.as_str())
                })
                .count();
            total_tareas.saturating_sub(hechas)
        })
        .collect();

    let restantes_actuales = restantes_por_dia.last().copied().unwrap_or(total_tareas);
    let terminadas = total_tareas.saturating_sub(restantes_actuales);
    let proyeccion = if sprint.cerrado {
        None
    } else {
        proyectar_sprint(&tareas, &sprint.fecha_inicio, fecha_fin, hoy)?
    };

    Ok(AvanceSprint {
        sprint_id: sprint.id,
        nombre: sprint.nombre,
        cerrado: sprint.cerrado,
        por_empezar,
        total_tareas,
        terminadas,
        restantes_actuales,
        dias,
        restantes_por_dia,
        proyeccion,
    })
}

/// Días que faltan para terminar `tareas` (0 si no falta ninguna). Solo mide tareas terminadas, sin importar
/// dónde, desde la primera que terminaron: las recientes pesan más y los días sin terminar ninguna también cuentan.
fn estimar_dias(tareas: &[Tarea], hoy: &str) -> Resultado<u32> {
    let hoy_fecha = parsear_fecha(hoy)?;
    let mut edades = Vec::new();
    let mut personas = std::collections::BTreeSet::new();
    let mut faltan = 0_u32;
    for t in tareas {
        if let Some(fc) = t.fecha_completada.as_deref().filter(|fc| *fc <= hoy) {
            edades.push((hoy_fecha - parsear_fecha(fc)?).num_days() as f64);
            continue;
        }
        if let Some(quien) = t.asignado_a.as_deref().filter(|q| !q.is_empty()) {
            personas.insert(quien.to_lowercase());
        }
        faltan += 1;
    }
    if faltan == 0 {
        return Ok(0);
    }
    let tipico = personas.len().max(1) as f64 * POR_PERSONA_AL_DIA;
    let ritmo = if edades.is_empty() {
        tipico
    } else {
        let peso = |dias: f64| 0.5_f64.powf(dias / MITAD_DIAS);
        // Desde que terminaron la primera.
        let recorridos = edades.iter().copied().fold(0.0, f64::max) + 1.0;
        let peso_dias: f64 = (0..recorridos as u32).map(|i| peso(f64::from(i))).sum();
        let general = (edades.len() as f64 + tipico * TIPICO_DIAS) / (recorridos + TIPICO_DIAS);
        let recientes: f64 = edades.iter().map(|d| peso(*d)).sum();
        let mezcla = MEZCLA_DIAS / (1.0 + recientes);
        (recientes + general * mezcla) / (peso_dias + mezcla)
    };
    Ok((f64::from(faltan) / ritmo)
        .ceil()
        .clamp(1.0, MAX_PROYECCION_BACKLOG) as u32)
}

fn calcular_serie_backlog(
    id: &str,
    nombre: &str,
    es_general: bool,
    fecha_inicio_base: &str,
    tareas: &[Tarea],
    hoy: &str,
) -> Resultado<AvanceBacklog> {
    let primera = tareas
        .iter()
        .map(|t| t.fecha_creacion.as_str())
        .min()
        .unwrap_or(fecha_inicio_base);
    let fin = if hoy < primera { primera } else { hoy };
    let dias = listar_dias(primera, fin)?;

    let restantes_por_dia: Vec<usize> = dias
        .iter()
        .map(|d| {
            let creadas = tareas
                .iter()
                .filter(|t| t.fecha_creacion.as_str() <= d.as_str())
                .count();
            let hechas = tareas
                .iter()
                .filter(|t| {
                    t.fecha_completada
                        .as_deref()
                        .is_some_and(|fc| fc <= d.as_str())
                })
                .count();
            creadas.saturating_sub(hechas)
        })
        .collect();

    let total_tareas = tareas.len();
    let terminadas_hoy = tareas
        .iter()
        .filter(|t| t.fecha_completada.as_deref().is_some_and(|fc| fc <= hoy))
        .count();
    let restantes_actuales = total_tareas.saturating_sub(terminadas_hoy);
    let terminado = total_tareas > 0 && restantes_actuales == 0;
    let fecha_ultimo_cierre = tareas
        .iter()
        .filter_map(|t| t.fecha_completada.as_deref())
        .max()
        .map(str::to_string);

    let desde = restar_dias(hoy, VENTANA_RITMO_DIAS)?;
    let salieron_4_semanas = tareas
        .iter()
        .filter(|t| {
            t.fecha_completada
                .as_deref()
                .is_some_and(|fc| fc > desde.as_str() && fc <= hoy)
        })
        .count();
    let entraron_4_semanas = tareas
        .iter()
        .filter(|t| t.fecha_creacion.as_str() > desde.as_str() && t.fecha_creacion.as_str() <= hoy)
        .count();
    // Si empezó hace menos de 4 semanas, el ritmo es sobre los días que lleva (mínimo una semana).
    let transcurridos = (dias.len() as f64).max(VENTANA_MINIMA_DIAS);
    let ventana = transcurridos.min(VENTANA_RITMO_DIAS as f64);
    let salen_por_semana = (salieron_4_semanas as f64) * 7.0 / ventana;
    let entran_por_semana = (entraron_4_semanas as f64) * 7.0 / ventana;
    let creciendo = entraron_4_semanas > salieron_4_semanas;

    let (dias_faltan_estimados, fecha_cierre_estimada) = if terminado {
        (Some(0), fecha_ultimo_cierre.clone())
    } else if restantes_actuales > 0 {
        let dias_faltan = estimar_dias(tareas, hoy)?;
        (Some(dias_faltan), Some(sumar_dias(hoy, dias_faltan)?))
    } else {
        (None, None)
    };

    Ok(AvanceBacklog {
        id: id.to_string(),
        nombre: nombre.to_string(),
        es_general,
        total_tareas,
        terminadas: terminadas_hoy,
        restantes_actuales,
        terminado,
        fecha_ultimo_cierre,
        dias,
        restantes_por_dia,
        ritmo: RitmoBacklog {
            entraron_4_semanas,
            salieron_4_semanas,
            entran_por_semana,
            salen_por_semana,
            creciendo,
        },
        dias_faltan_estimados,
        fecha_cierre_estimada,
        estimacion_inicial: restantes_actuales > 0 && terminadas_hoy == 0,
    })
}

/// Calcula los datos de la gráfica de Avance de un backlog (`con_fecha = false`, #115).
pub fn datos_backlog(c: &Connection, backlog_id: &str, hoy: &str) -> Resultado<AvanceBacklog> {
    let backlog = db_sprints::obtener(c, backlog_id.trim())?;
    if backlog.con_fecha {
        return Err(Error::Validacion(format!(
            "{} es un sprint con fecha, no un backlog",
            backlog.id
        )));
    }
    let tareas: Vec<Tarea> = db_tareas::listar(c)?
        .into_iter()
        .filter(|t| !t.eliminada && t.backlog_id.as_deref() == Some(backlog.id.as_str()))
        .collect();
    calcular_serie_backlog(
        &backlog.id,
        &backlog.nombre,
        false,
        &backlog.fecha_inicio,
        &tareas,
        hoy,
    )
}

/// Calcula los datos de la vista **General** en Avance: todas las tareas del
/// proyecto fuera de la Papelera, estén o no en un sprint o backlog (cada una contada una vez).
pub fn datos_general(c: &Connection, hoy: &str) -> Resultado<AvanceBacklog> {
    let sprints = db_sprints::listar(c)?;
    let inicio_min = sprints
        .iter()
        .map(|s| s.fecha_inicio.as_str())
        .min()
        .unwrap_or(hoy);
    let tareas: Vec<Tarea> = db_tareas::listar(c)?
        .into_iter()
        .filter(|t| !t.eliminada)
        .collect();
    calcular_serie_backlog("general", "General", true, inicio_min, &tareas, hoy)
}

#[cfg(test)]
mod tests {

    use chrono::{DateTime, Utc};
    use tempfile::TempDir;

    use super::*;
    use crate::db::{usuarios, Db};

    use crate::modelo::{EstadoTarea, Rol, TipoTarea};
    use crate::sprints::{
        asignar_tarea_a_backlog, asignar_tarea_a_sprint, cerrar_sprint, crear_sprint,
        DatosNuevoSprint,
    };
    use crate::tareas::{cambiar_estado, crear, AutorTarea, DatosNuevaTarea};

    const ADMIN: &str = "admin@estudio.com";
    const LIDER: &str = "lider@estudio.com";
    const HOY_INICIO: &str = "2026-11-01";

    struct Entorno {
        _tmp: TempDir,
        db_a: Db,
        db_b: Db,
    }

    fn setup() -> Entorno {
        let tmp = TempDir::new().unwrap();
        let compartida = tmp.path().join("compartida");
        std::fs::create_dir_all(&compartida).unwrap();
        let local_a = tmp
            .path()
            .join("datos_a")
            .join("proyectos")
            .join("estudio-avance");
        let local_b = tmp
            .path()
            .join("datos_b")
            .join("proyectos")
            .join("estudio-avance");

        let db_a = Db::abrir(&local_a).unwrap();
        let db_b = Db::abrir(&local_b).unwrap();

        let admin_fila = crate::db::usuarios::Usuario {
            email: ADMIN.into(),
            nombre: "Admin".into(),
            apellido: "Uno".into(),
            rol: Rol::Administrador,
            fecha_alta: HOY_INICIO.into(),
        };
        usuarios::insertar(db_a.conexion(), &admin_fila).unwrap();
        usuarios::insertar(db_b.conexion(), &admin_fila).unwrap();

        let lider_fila = crate::db::usuarios::Usuario {
            email: LIDER.into(),
            nombre: "Lider".into(),
            apellido: "Uno".into(),
            rol: Rol::Lider,
            fecha_alta: HOY_INICIO.into(),
        };
        usuarios::insertar(db_a.conexion(), &lider_fila).unwrap();
        usuarios::insertar(db_b.conexion(), &lider_fila).unwrap();

        Entorno {
            _tmp: tmp,
            db_a,
            db_b,
        }
    }

    fn autor_lider() -> AutorTarea<'static> {
        AutorTarea {
            email: LIDER,
            rol: Rol::Lider,
        }
    }

    fn autor_admin() -> AutorTarea<'static> {
        AutorTarea {
            email: ADMIN,
            rol: Rol::Administrador,
        }
    }

    fn mk_tarea(e: &Entorno, titulo: &str, fecha: &str, ts: &str) -> Tarea {
        crear(
            e.db_a.conexion(),
            &autor_lider(),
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
            ts,
            fecha,
        )
        .unwrap()
    }

    #[test]
    fn sprint_restantes_ideal_proyeccion_por_empezar_y_cerrado() {
        let e = setup();
        // Sprint de 4 días (nov 10 -> nov 14 => 5 días calendario).
        let s1 = crear_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &DatosNuevoSprint {
                nombre: "Sprint Burndown",
                descripcion: "",
                con_fecha: true,
                duracion_dias: Some(4),
            },
            "2026-11-10T09:00:00.000Z",
            "2026-11-10",
        )
        .unwrap();

        let t1 = mk_tarea(&e, "T1", "2026-11-10", "2026-11-10T09:00:01.000Z");
        let t2 = mk_tarea(&e, "T2", "2026-11-10", "2026-11-10T09:00:02.000Z");
        let t3 = mk_tarea(&e, "T3", "2026-11-10", "2026-11-10T09:00:03.000Z");
        let t4 = mk_tarea(&e, "T4", "2026-11-10", "2026-11-10T09:00:04.000Z");
        for (i, t) in [&t1, &t2, &t3, &t4].into_iter().enumerate() {
            asignar_tarea_a_sprint(
                e.db_a.conexion(),
                &autor_lider(),
                &t.id,
                Some(&s1.id),
                &format!("2026-11-10T09:01:0{i}.000Z"),
            )
            .unwrap();
        }

        // Antes de fecha_inicio: solo proyección (`restantes_por_dia` vacío, `por_empezar = true`).
        let antes = datos_sprint(e.db_a.conexion(), &s1.id, "2026-11-08").unwrap();
        assert!(antes.por_empezar);
        assert_eq!(
            antes.dias,
            vec![
                "2026-11-10",
                "2026-11-11",
                "2026-11-12",
                "2026-11-13",
                "2026-11-14"
            ]
        );
        assert!(antes.restantes_por_dia.is_empty());
        // Sin nada terminado: ritmo típico (4 tareas a 2 por semana = 14 días) desde el primer día.
        let basica = antes.proyeccion.unwrap();
        assert!(!basica.tiene_avance);
        assert_eq!(basica.fecha_cierre_estimada, "2026-11-24");
        assert!(!basica.a_tiempo);

        // Completa T1 el nov 10 y T2 el nov 11 => en curso el nov 12: [3, 2, 2], regresión m = -0.5, a tiempo? no (dia 16 > 14) / o en nov 11: [3, 2], m = -1, x=4 => nov 14 exacto!
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t1.id,
            EstadoTarea::Terminada,
            "2026-11-10T18:00:00.000Z",
        )
        .unwrap();
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t2.id,
            EstadoTarea::Terminada,
            "2026-11-11T18:00:00.000Z",
        )
        .unwrap();

        let dia2 = datos_sprint(e.db_a.conexion(), &s1.id, "2026-11-11").unwrap();
        assert!(!dia2.por_empezar);
        assert_eq!(dia2.restantes_por_dia, vec![3, 2]);
        let proy = dia2.proyeccion.unwrap();
        assert!(proy.tiene_avance);
        assert_eq!(proy.fecha_cierre_estimada, "2026-11-15");
        assert!(!proy.a_tiempo);

        // Sin avance (solo 1 tarea en curso sin completar entre nov 10..12 en un sprint paralelo S-2).
        let s2 = crear_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &DatosNuevoSprint {
                nombre: "Plano",
                descripcion: "",
                con_fecha: true,
                duracion_dias: Some(4),
            },
            "2026-11-10T09:02:00.000Z",
            "2026-11-10",
        )
        .unwrap();
        let tp = mk_tarea(&e, "TP", "2026-11-10", "2026-11-10T09:02:01.000Z");
        asignar_tarea_a_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &tp.id,
            Some(&s2.id),
            "2026-11-10T09:02:02.000Z",
        )
        .unwrap();
        let sin_avance = datos_sprint(e.db_a.conexion(), &s2.id, "2026-11-12").unwrap();
        assert_eq!(sin_avance.restantes_por_dia, vec![1, 1, 1]);
        let plana = sin_avance.proyeccion.unwrap();
        assert!(!plana.tiene_avance);
        assert_eq!(plana.fecha_cierre_estimada, "2026-11-16");
        // Vencido y todavía abierto: sigue saliendo desde hoy.
        let vencido = datos_sprint(e.db_a.conexion(), &s2.id, "2026-11-30").unwrap();
        assert_eq!(
            vencido.proyeccion.unwrap().fecha_cierre_estimada,
            "2026-12-04"
        );
        // Terminado y cerrado después del límite: cuenta como terminado.
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &tp.id,
            EstadoTarea::Terminada,
            "2026-11-17T18:00:00.000Z",
        )
        .unwrap();
        if !db_sprints::obtener(e.db_a.conexion(), &s2.id)
            .unwrap()
            .cerrado
        {
            let tarde = datos_sprint(e.db_a.conexion(), &s2.id, "2026-11-18").unwrap();
            assert_eq!(tarde.restantes_actuales, 0);
            cerrar_sprint(
                e.db_a.conexion(),
                &autor_admin(),
                &s2.id,
                "2026-11-18T20:00:00.000Z",
                "2026-11-18",
            )
            .unwrap();
        }
        let tarde = datos_sprint(e.db_a.conexion(), &s2.id, "2026-11-30").unwrap();
        assert!(tarde.cerrado);
        assert_eq!((tarde.terminadas, tarde.restantes_actuales), (1, 0));

        // Al cerrar S-1 el nov 11, liberar t3/t4 NO borra la copia histórica del reporte: la gráfica
        // del sprint cerrado usa `reportes_sprint` (sigue mostrando 4 tareas totales).
        cerrar_sprint(
            e.db_a.conexion(),
            &autor_admin(),
            &s1.id,
            "2026-11-11T20:00:00.000Z",
            "2026-11-11",
        )
        .unwrap();
        let cerrado = datos_sprint(e.db_a.conexion(), &s1.id, "2026-11-20").unwrap();
        assert!(cerrado.cerrado);
        assert_eq!(cerrado.total_tareas, 4);
        assert_eq!(cerrado.restantes_por_dia, vec![3, 2]);
        assert_eq!(cerrado.restantes_actuales, 2);
    }

    #[test]
    fn ritmo_de_algo_nuevo_y_sin_cierres_recientes() {
        let tarea = |id: &str, creada: &str, hecha: Option<&str>| {
            let mut t = Tarea::nueva(id, id, TipoTarea::Scripting, ADMIN, creada);
            t.fecha_completada = hecha.map(str::to_string);
            t
        };
        let serie = |tareas: &[Tarea], hoy: &str| {
            calcular_serie_backlog("general", "General", true, hoy, tareas, hoy).unwrap()
        };
        let nuevo = || {
            [
                tarea("T-1", "2026-11-01", Some("2026-11-05")),
                tarea("T-2", "2026-11-01", Some("2026-11-09")),
                tarea("T-3", "2026-11-01", None),
                tarea("T-4", "2026-11-01", None),
            ]
        };
        // Mismos casos que `frontend/scripts/probar-estimacion.mjs`.
        assert_eq!(serie(&nuevo(), "2026-11-10").dias_faltan_estimados, Some(7));
        // 100 días después sin cerrar nada más: la fecha se aleja.
        let parado = serie(&nuevo(), "2027-02-08");
        assert_eq!(parado.ritmo.salieron_4_semanas, 0);
        assert_eq!(parado.dias_faltan_estimados, Some(65));
        assert!(!parado.estimacion_inicial);
        // Los mismos 2 cierres, pero esta semana: se acerca.
        let mut racha = nuevo();
        racha[0].fecha_completada = Some("2027-02-05".into());
        racha[1].fecha_completada = Some("2027-02-07".into());
        assert_eq!(serie(&racha, "2027-02-08").dias_faltan_estimados, Some(6));
        // Nada terminado nunca: ritmo típico.
        let inicial = serie(&nuevo()[2..], "2026-11-10");
        assert_eq!(inicial.dias_faltan_estimados, Some(7));
        assert!(inicial.estimacion_inicial);
    }

    #[test]
    fn backlog_y_general_calculan_restantes_ritmo_4_semanas_y_cierre_sin_duplicar() {
        let e = setup();
        let s1 = crear_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &DatosNuevoSprint {
                nombre: "S1",
                descripcion: "",
                con_fecha: true,
                duracion_dias: Some(14),
            },
            "2026-10-01T10:00:00.000Z",
            "2026-10-01",
        )
        .unwrap();
        let b1 = crear_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &DatosNuevoSprint {
                nombre: "Backlog Juego",
                descripcion: "",
                con_fecha: false,
                duracion_dias: None,
            },
            "2026-10-15T10:00:00.000Z",
            "2026-10-15",
        )
        .unwrap();
        let b2 = crear_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &DatosNuevoSprint {
                nombre: "Backlog Terminado",
                descripcion: "",
                con_fecha: false,
                duracion_dias: None,
            },
            "2026-10-15T10:00:01.000Z",
            "2026-10-15",
        )
        .unwrap();

        // Tareas en B-1 + compartida con S-1 (no debe duplicarse en General), más una suelta, que también cuenta.
        let t1 = mk_tarea(
            &e,
            "Hecha antigua",
            "2026-10-10",
            "2026-10-10T10:00:00.000Z",
        ); // fuera ventana 4 sem
        let t2 = mk_tarea(
            &e,
            "Hecha reciente en B1 y S1",
            "2026-11-01",
            "2026-11-01T10:00:00.000Z",
        );
        let t3 = mk_tarea(
            &e,
            "Hecha reciente",
            "2026-11-05",
            "2026-11-05T10:00:00.000Z",
        );
        let t4 = mk_tarea(&e, "Abierta B1", "2026-11-10", "2026-11-10T10:00:00.000Z");
        let t5 = mk_tarea(&e, "Abierta B1 2", "2026-11-12", "2026-11-12T10:00:00.000Z");
        let t_b2 = mk_tarea(&e, "Hecha B2", "2026-10-20", "2026-10-20T10:00:00.000Z");
        let t_suelta = mk_tarea(
            &e,
            "Suelta también entra en General",
            "2026-11-01",
            "2026-11-01T10:01:00.000Z",
        );
        let _ = t_suelta;

        for (i, t) in [&t1, &t2, &t3, &t4, &t5].into_iter().enumerate() {
            asignar_tarea_a_backlog(
                e.db_a.conexion(),
                &autor_lider(),
                &t.id,
                Some(&b1.id),
                &format!("2026-11-12T10:01:0{i}.000Z"),
            )
            .unwrap();
        }
        asignar_tarea_a_sprint(
            e.db_a.conexion(),
            &autor_lider(),
            &t2.id,
            Some(&s1.id),
            "2026-11-12T10:02:00.000Z",
        )
        .unwrap();
        asignar_tarea_a_backlog(
            e.db_a.conexion(),
            &autor_lider(),
            &t_b2.id,
            Some(&b2.id),
            "2026-11-12T10:02:01.000Z",
        )
        .unwrap();

        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t1.id,
            EstadoTarea::Terminada,
            "2026-10-12T10:00:00.000Z",
        )
        .unwrap();
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t2.id,
            EstadoTarea::Terminada,
            "2026-11-03T10:00:00.000Z",
        )
        .unwrap();
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t3.id,
            EstadoTarea::Terminada,
            "2026-11-10T10:00:00.000Z",
        )
        .unwrap();
        cambiar_estado(
            e.db_a.conexion(),
            &autor_lider(),
            &t_b2.id,
            EstadoTarea::Terminada,
            "2026-10-25T10:00:00.000Z",
        )
        .unwrap();

        let hoy = "2026-11-16"; // ventana 4 sem: > 2026-10-19 y <= 2026-11-16
        let av_b1 = datos_backlog(e.db_a.conexion(), &b1.id, hoy).unwrap();
        assert!(!av_b1.es_general);
        assert_eq!(av_b1.dias.first().map(String::as_str), Some("2026-10-10")); // primera tarea del backlog
        assert_eq!(av_b1.dias.last().map(String::as_str), Some(hoy));
        assert_eq!(av_b1.total_tareas, 5);
        assert_eq!(av_b1.terminadas, 3);
        assert_eq!(av_b1.restantes_actuales, 2);
        // En ventana (> 2026-10-19): entraron 4 (nov 1, 5, 10, 12); salieron 2 (nov 3, 10; oct 12 queda fuera)
        assert_eq!(av_b1.ritmo.entraron_4_semanas, 4);
        assert_eq!(av_b1.ritmo.salieron_4_semanas, 2);
        assert!((av_b1.ritmo.entran_por_semana - 1.0).abs() < 1e-9);
        assert!((av_b1.ritmo.salen_por_semana - 0.5).abs() < 1e-9);
        assert!(av_b1.ritmo.creciendo);
        assert_eq!(av_b1.dias_faltan_estimados, Some(19));
        assert_eq!(av_b1.fecha_cierre_estimada.as_deref(), Some("2026-12-05"));

        // B2 terminado: fecha último cierre = 2026-10-25
        let av_b2 = datos_backlog(e.db_a.conexion(), &b2.id, hoy).unwrap();
        assert!(av_b2.terminado);
        assert_eq!(av_b2.fecha_ultimo_cierre.as_deref(), Some("2026-10-25"));
        assert_eq!(av_b2.dias_faltan_estimados, Some(0));

        // General: incluye B1 (5) + B2 (1) + `t_suelta`, sin duplicar `t2` que está en B1 y S1 -> total 7.
        let gen = datos_general(e.db_a.conexion(), hoy).unwrap();
        assert!(gen.es_general);
        assert_eq!(gen.total_tareas, 7);
        assert_eq!(gen.terminadas, 4);
        assert_eq!(gen.restantes_actuales, 3);
        assert_eq!(gen.dias.first().map(String::as_str), Some("2026-10-10"));

        // Sincroniza máquina B y comprueba cálculos idénticos.
        let ahora = DateTime::parse_from_rfc3339("2026-11-16T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        crate::eventos::servidor_de_prueba::entregar(e.db_b.conexion(), ahora).unwrap();
        assert_eq!(datos_general(e.db_b.conexion(), hoy).unwrap(), gen);
    }

    /// **Prueba en el entorno real** (CLAUDE.md, issue #115): contra
    /// `BranchBoard-Pruebas/BranchBoard-Pruebas@MiguelM17@unity` + OneDrive real,
    /// ejerce los comandos Tauri `datos_avance_sprint_en`, `datos_avance_backlog_en`
    /// y `datos_avance_general_en` sobre:
    /// 1. Sprint en curso (verifica restantes por día y proyección).
    /// 2. Sprint ya cerrado manualmente (grafica desde la copia de `reportes_sprint`).
    /// 3. Backlog (restantes por día, ritmo de 4 semanas y cierre estimado).
    /// 4. General (todas las tareas en algún sprint o backlog sin duplicar,
    ///    incluyendo las sueltas).
    /// 5. Sincronización en máquina B por OneDrive obteniendo métricas idénticas.
    ///
    /// Al terminar borra el workspace y la subcarpeta de OneDrive.
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_datos_avance() {
        use crate::cm::Comando;
        use crate::comandos::acceso::entrar_en;
        use crate::comandos::datos::carpeta_abierta;
        use crate::comandos::sprints::{
            asignar_tarea_a_backlog_en, asignar_tarea_a_sprint_en, cerrar_sprint_en,
            crear_sprint_en, datos_avance_backlog_en, datos_avance_general_en,
            datos_avance_sprint_en,
        };
        use crate::comandos::tareas::cambiar_estado_en;
        use crate::estado::AppState;
        use crate::modelo::hoy_local;

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let nube_tmp = tempfile::tempdir().unwrap();
        let nube = nube_tmp.path().to_path_buf();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let compartida = nube.join(format!("BranchBoard-prueba-115-{sufijo}"));
        std::fs::create_dir_all(&compartida).unwrap();

        let estado_a = AppState::default();
        let ws_a = tempfile::tempdir().unwrap();
        let datos_a = tempfile::tempdir().unwrap();
        let maquina_b = tempfile::tempdir().unwrap();
        let ruta_ws = ws_a.path().to_string_lossy().to_string();

        Comando::cm()
            .args(["workspace", "create"])
            .arg(format!("bb-prueba-115-{sufijo}"))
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
            let ayer = (chrono::Local::now().date_naive() - Days::new(1))
                .format("%Y-%m-%d")
                .to_string();
            let hace_4_dias = (chrono::Local::now().date_naive() - Days::new(4))
                .format("%Y-%m-%d")
                .to_string();
            let pausa = || std::thread::sleep(std::time::Duration::from_millis(5));
            let ahora_pausa = || {
                pausa();
                crate::modelo::ahora_iso()
            };

            estado_a
                .con_db(|db_a| {
                    Ok::<_, crate::error::Error>({
                        let u = crate::identidad::equipo::alta_de_prueba(
                            db_a.conexion(),
                            LIDER,
                            Rol::Lider,
                            &hoy_real,
                        );
                        crate::db::usuarios::insertar(db_b.conexion(), &u).unwrap();
                        u
                    })
                })
                .unwrap();

            // Sprint en curso S-1 (iniciado hace 4 días, duración 10), backlog B-1 y tarea suelta.
            let s1 = estado_a
                .con_db(|db_a| {
                    crear_sprint(
                        db_a.conexion(),
                        &autor_lider(),
                        &DatosNuevoSprint {
                            nombre: "Sprint En Curso",
                            descripcion: "",
                            con_fecha: true,
                            duracion_dias: Some(10),
                        },
                        &ahora_pausa(),
                        &hace_4_dias,
                    )
                })
                .unwrap();
            pausa();
            let b1 = crear_sprint_en(&estado_a, "Backlog Avance", "", false, None).unwrap();
            pausa();

            let (t_s1_ayer, t_s1_hoy, t_b1_pend, t_suelta) = estado_a
                .con_db(|db_a| {
                    let mk = |titulo: &str, f: &str| {
                        crear(
                            db_a.conexion(),
                            &autor_lider(),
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
                            &ahora_pausa(),
                            f,
                        )
                    };
                    let t1 = mk("Hecha ayer", &hace_4_dias)?;
                    let t2 = mk("En curso S1 y B1", &ayer)?;
                    let t3 = mk("Pendiente en B1", &hace_4_dias)?;
                    let t4 = mk("Suelta fuera de General", &hoy_real)?;
                    Ok((t1, t2, t3, t4))
                })
                .unwrap();
            let _ = t_suelta;

            asignar_tarea_a_sprint_en(&estado_a, &t_s1_ayer.id, Some(&s1.id)).unwrap();
            pausa();
            asignar_tarea_a_sprint_en(&estado_a, &t_s1_hoy.id, Some(&s1.id)).unwrap();
            pausa();
            asignar_tarea_a_backlog_en(&estado_a, &t_s1_hoy.id, Some(&b1.id)).unwrap();
            pausa();
            asignar_tarea_a_backlog_en(&estado_a, &t_b1_pend.id, Some(&b1.id)).unwrap();
            pausa();

            // Completa t_s1_ayer -> en S-1 pasa de 2 a 1 restantes a lo largo de 5 días -> tiene avance!
            cambiar_estado_en(&estado_a, &t_s1_ayer.id, EstadoTarea::Terminada).unwrap();
            pausa();

            let av_s1 = datos_avance_sprint_en(&estado_a, &s1.id).unwrap();
            assert_eq!(av_s1.dias.len(), 11);
            assert_eq!(av_s1.restantes_por_dia.len(), 5);
            assert_eq!(av_s1.restantes_actuales, 1);

            let av_b1 = datos_avance_backlog_en(&estado_a, &b1.id).unwrap();
            assert_eq!(av_b1.total_tareas, 2);
            assert_eq!(av_b1.restantes_actuales, 2);
            assert_eq!(av_b1.ritmo.salieron_4_semanas, 0);
            assert!(av_b1.estimacion_inicial && av_b1.fecha_cierre_estimada.is_some());

            // General: t_s1_ayer + t_s1_hoy (solo 1 vez aunque esté en S1 y B1) + t_b1_pend + t_suelta = 4.
            let gen_antes = datos_avance_general_en(&estado_a).unwrap();
            assert!(gen_antes.es_general);
            assert_eq!(gen_antes.total_tareas, 4);
            assert_eq!(gen_antes.terminadas, 1);
            assert_eq!(gen_antes.ritmo.salieron_4_semanas, 1);
            assert!(gen_antes.fecha_cierre_estimada.is_some());

            // Cerramos S-1: libera t_s1_hoy, pero la gráfica del sprint cerrado sigue mostrando 2 tareas de su reporte.
            cerrar_sprint_en(&estado_a, &s1.id).unwrap();
            pausa();
            let av_s1_cerrado = datos_avance_sprint_en(&estado_a, &s1.id).unwrap();
            assert!(av_s1_cerrado.cerrado);
            assert_eq!(av_s1_cerrado.total_tareas, 2);

            std::thread::sleep(std::time::Duration::from_secs(2));

            let ahora = Utc::now() + chrono::Duration::minutes(1);
            let sync_b =
                crate::eventos::servidor_de_prueba::entregar(db_b.conexion(), ahora).unwrap();
            println!("B sincroniza datos de avance por el servidor de prueba: {sync_b:?}");
            assert_eq!(sync_b.descartados, 0);

            assert_eq!(
                datos_sprint(db_b.conexion(), &s1.id, &hoy_real).unwrap(),
                av_s1_cerrado
            );
            assert_eq!(
                datos_backlog(db_b.conexion(), &b1.id, &hoy_real).unwrap(),
                av_b1
            );
            assert_eq!(
                datos_general(db_b.conexion(), &hoy_real).unwrap(),
                datos_avance_general_en(&estado_a).unwrap()
            );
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
