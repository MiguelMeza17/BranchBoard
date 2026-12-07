//! Última lista de archivos pendientes reportada por cada equipo del proyecto.
//! Solo viajan rutas relativas y estados de Unity VC, nunca contenido ni rutas del sistema.

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::configuracion;
use crate::error::{Error, Resultado};
use crate::eventos::{self, Evento};
use crate::modelo::normalizar_email;

pub const TIPO: &str = "actualizar_archivos_pendientes";
pub const CLAVE_ORIGEN: &str = "actividad_pendiente_origen";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivoPendiente {
    pub ruta: String,
    pub estado: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruta_anterior: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatosActividad {
    pub origen: String,
    pub rama: String,
    pub archivos: Vec<ArchivoPendiente>,
    pub observado_en: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActividadPendiente {
    pub usuario: String,
    #[serde(flatten)]
    pub datos: DatosActividad,
    pub local: bool,
}

fn ruta_relativa(ruta: &str) -> bool {
    !ruta.is_empty()
        && ruta.len() <= 2048
        && !ruta.starts_with('/')
        && !ruta.contains(['\\', ':', '\0', '\n', '\r'])
        && ruta
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

pub(crate) fn normalizar_ruta(ruta: &str) -> Resultado<String> {
    let normalizada = ruta.replace('\\', "/");
    if !ruta_relativa(&normalizada) {
        return Err(Error::Validacion(
            "Unity VC devolvió una ruta que no es relativa al proyecto".into(),
        ));
    }
    Ok(normalizada)
}

fn validar(datos: &mut DatosActividad) -> Resultado<()> {
    if datos.origen.len() != 32
        || !datos.origen.bytes().all(|b| b.is_ascii_hexdigit())
        || !(datos.rama == "/main" || datos.rama.starts_with("/main/"))
        || datos.rama.len() > 1024
        || datos.rama.contains(['\n', '\r', '\0'])
        || datos.archivos.len() > 5000
    {
        return Err(Error::Validacion(
            "Lista de archivos pendientes no válida".into(),
        ));
    }
    let momento = DateTime::parse_from_rfc3339(&datos.observado_en)
        .map_err(|_| Error::Validacion("Fecha de actividad no válida".into()))?;
    datos.observado_en = momento
        .with_timezone(&Utc)
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    for archivo in &datos.archivos {
        if !ruta_relativa(&archivo.ruta)
            || archivo
                .ruta_anterior
                .as_deref()
                .is_some_and(|r| !ruta_relativa(r))
            || archivo.estado.is_empty()
            || archivo.estado.len() > 20
            || !archivo
                .estado
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b == b'+')
        {
            return Err(Error::Validacion(
                "Ruta o estado de archivo pendiente no válido".into(),
            ));
        }
    }
    datos.archivos.sort_by(|a, b| a.ruta.cmp(&b.ruta));
    datos.archivos.dedup_by(|a, b| a == b);
    Ok(())
}

fn guardar(c: &Connection, usuario: &str, datos: &DatosActividad) -> Resultado<()> {
    c.execute(
        "INSERT INTO actividad_pendiente (usuario, origen, rama, archivos, observado_en)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (usuario, origen) DO UPDATE SET rama=excluded.rama,
             archivos=excluded.archivos, observado_en=excluded.observado_en
         WHERE excluded.observado_en >= actividad_pendiente.observado_en",
        params![
            normalizar_email(usuario),
            datos.origen,
            datos.rama,
            serde_json::to_string(&datos.archivos).map_err(|e| Error::Interno(e.to_string()))?,
            datos.observado_en
        ],
    )?;
    Ok(())
}

/// Publica solo si cambió la lista o la rama, no un evento por cada sondeo.
pub fn registrar(
    c: &Connection,
    usuario: &str,
    rama: &str,
    archivos: Vec<ArchivoPendiente>,
    ahora: &str,
) -> Resultado<bool> {
    crate::identidad::permisos::usuario_actual(c, usuario)?;
    let origen = match configuracion::leer(c, CLAVE_ORIGEN)? {
        Some(id) => id,
        None => {
            let id = eventos::uuid();
            configuracion::guardar(c, CLAVE_ORIGEN, &id, usuario, ahora)?;
            id
        }
    };
    let mut datos = DatosActividad {
        origen,
        rama: rama.into(),
        archivos,
        observado_en: ahora.into(),
    };
    validar(&mut datos)?;
    let anterior: Option<(String, String)> = c
        .query_row(
            "SELECT rama, archivos FROM actividad_pendiente WHERE usuario=?1 AND origen=?2",
            params![normalizar_email(usuario), datos.origen],
            |f| Ok((f.get(0)?, f.get(1)?)),
        )
        .optional()?;
    let json = serde_json::to_string(&datos.archivos).map_err(|e| Error::Interno(e.to_string()))?;
    if anterior
        .as_ref()
        .is_some_and(|(r, a)| r == &datos.rama && a == &json)
    {
        return Ok(false);
    }
    let mut evento = Evento::nuevo(
        TIPO,
        None,
        usuario,
        serde_json::to_value(&datos).map_err(|e| Error::Interno(e.to_string()))?,
    );
    evento.timestamp = datos.observado_en.clone();
    eventos::publicar(c, &evento, |tx| guardar(tx, usuario, &datos))?;
    Ok(true)
}

/// El autor siempre procede del evento autenticado, nunca del payload.
pub fn aplicar_evento(c: &Connection, evento: &Evento) -> Resultado<()> {
    crate::identidad::permisos::usuario_actual(c, &evento.usuario)?;
    let mut datos: DatosActividad = serde_json::from_value(evento.payload.clone())
        .map_err(|_| Error::Validacion("Actividad pendiente no válida".into()))?;
    validar(&mut datos)?;
    guardar(c, &evento.usuario, &datos)
}

pub fn listar(c: &Connection, usuario_local: &str) -> Resultado<Vec<ActividadPendiente>> {
    let origen_local = configuracion::leer(c, CLAVE_ORIGEN)?;
    let mut consulta = c.prepare(
        "SELECT a.usuario, a.origen, a.rama, a.archivos, a.observado_en
         FROM actividad_pendiente a JOIN usuarios u ON lower(u.email)=lower(a.usuario)
         ORDER BY a.usuario, a.origen",
    )?;
    let filas = consulta.query_map([], |f| {
        Ok((
            f.get::<_, String>(0)?,
            f.get::<_, String>(1)?,
            f.get::<_, String>(2)?,
            f.get::<_, String>(3)?,
            f.get::<_, String>(4)?,
        ))
    })?;
    let mut resultado = Vec::new();
    for fila in filas {
        let (usuario, origen, rama, archivos, observado_en) = fila?;
        let local =
            usuario == normalizar_email(usuario_local) && origen_local.as_ref() == Some(&origen);
        resultado.push(ActividadPendiente {
            usuario,
            local,
            datos: DatosActividad {
                origen,
                rama,
                archivos: serde_json::from_str(&archivos)
                    .map_err(|e| Error::BaseDatos(e.to_string()))?,
                observado_en,
            },
        });
    }
    Ok(resultado)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        usuarios::{self, Usuario},
        Db,
    };
    use crate::eventos::lectura::{aplicar_evento, Aplicacion};
    use crate::modelo::Rol;

    fn db() -> Db {
        let db = Db::en_memoria().unwrap();
        for email in ["ana@example.test", "bea@example.test"] {
            usuarios::insertar(
                db.conexion(),
                &Usuario {
                    email: email.into(),
                    nombre: "Persona".into(),
                    apellido: String::new(),
                    rol: Rol::Desarrollador,
                    fecha_alta: "2026-12-07".into(),
                },
            )
            .unwrap();
        }
        configuracion::guardar(
            db.conexion(),
            configuracion::CLAVE_PROYECTO_SERVIDOR,
            "proyecto-de-prueba",
            "ana@example.test",
            "2026-12-07",
        )
        .unwrap();
        db
    }
    fn archivos() -> Vec<ArchivoPendiente> {
        vec![
            ArchivoPendiente {
                ruta: "Assets/Scripts/Cama.cs".into(),
                estado: "CH".into(),
                ruta_anterior: None,
            },
            ArchivoPendiente {
                ruta: "Assets/Materiales/Luz & color.mat".into(),
                estado: "AD".into(),
                ruta_anterior: None,
            },
        ]
    }
    fn ultimo_evento(db: &Db) -> Evento {
        let (payload, fecha): (String, String) = db
            .conexion()
            .query_row(
                "SELECT payload, creado_en FROM bandeja_salida ORDER BY rowid DESC LIMIT 1",
                [],
                |f| Ok((f.get(0)?, f.get(1)?)),
            )
            .unwrap();
        Evento {
            tipo: TIPO.into(),
            tarea_id: None,
            usuario: "ana@example.test".into(),
            timestamp: fecha,
            payload: serde_json::from_str(&payload).unwrap(),
        }
    }
    #[test]
    fn dos_equipos_comparten_la_lista_por_el_aplicador_real_de_eventos() {
        let a = db();
        let b = db();
        assert!(registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/tarea",
            archivos(),
            "2026-12-07T20:00:00Z"
        )
        .unwrap());
        assert!(!registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/tarea",
            archivos(),
            "2026-12-07T20:01:00Z"
        )
        .unwrap());
        assert_eq!(
            crate::eventos::bandeja::pendientes(a.conexion()).unwrap(),
            1
        );
        assert_eq!(
            aplicar_evento(b.conexion(), &ultimo_evento(&a)).unwrap(),
            Aplicacion::Aplicado
        );
        let reportes = listar(b.conexion(), "bea@example.test").unwrap();
        assert_eq!(reportes.len(), 1);
        assert!(!reportes[0].local);
        assert_eq!(reportes[0].usuario, "ana@example.test");
        assert_eq!(reportes[0].datos.archivos.len(), 2);
        assert!(listar(a.conexion(), "ana@example.test").unwrap()[0].local);
        let foto = crate::eventos::importacion::foto(a.conexion()).unwrap();
        assert!(foto["tablas"]["configuracion_proyecto"]
            .as_array()
            .unwrap()
            .iter()
            .all(|fila| fila["clave"] != CLAVE_ORIGEN));
        assert!(foto["tablas"].get("actividad_pendiente").is_none());
        assert!(registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/tarea",
            vec![],
            "2026-12-07T20:02:00Z"
        )
        .unwrap());
        aplicar_evento(b.conexion(), &ultimo_evento(&a)).unwrap();
        assert!(listar(b.conexion(), "bea@example.test").unwrap()[0]
            .datos
            .archivos
            .is_empty());
    }
    #[test]
    fn reportes_tardios_y_autor_falsificado_no_pisan_otro_reporte() {
        let a = db();
        let b = db();
        registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/tarea",
            archivos(),
            "2026-12-07T20:00:00Z",
        )
        .unwrap();
        let viejo = ultimo_evento(&a);
        registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/otra",
            vec![],
            "2026-12-07T20:01:00Z",
        )
        .unwrap();
        aplicar_evento(b.conexion(), &ultimo_evento(&a)).unwrap();
        aplicar_evento(b.conexion(), &viejo).unwrap();
        assert_eq!(
            listar(b.conexion(), "bea@example.test").unwrap()[0]
                .datos
                .rama,
            "/main/dev/otra"
        );
        let mut otro = viejo;
        otro.usuario = "bea@example.test".into();
        otro.payload["usuario"] = serde_json::json!("ana@example.test");
        aplicar_evento(b.conexion(), &otro).unwrap();
        assert_eq!(listar(b.conexion(), "bea@example.test").unwrap().len(), 2);
    }
    #[test]
    fn rechaza_rutas_del_sistema_y_autores_fuera_del_equipo() {
        let a = db();
        registrar(
            a.conexion(),
            "ana@example.test",
            "/main/dev/tarea",
            archivos(),
            "2026-12-07T20:00:00Z",
        )
        .unwrap();
        for ruta in [
            "C:/Usuarios/secreto.txt",
            "../secreto",
            "/home/secreto",
            "Assets/../secreto",
            "Assets\\secreto",
            "Assets/archivo\n",
        ] {
            let mut ev = ultimo_evento(&a);
            ev.payload["archivos"][0]["ruta"] = serde_json::json!(ruta);
            assert!(matches!(
                aplicar_evento(a.conexion(), &ev).unwrap(),
                Aplicacion::Descartado(_)
            ));
        }
        let mut ev = ultimo_evento(&a);
        ev.usuario = "ajeno@example.test".into();
        assert!(matches!(
            aplicar_evento(a.conexion(), &ev).unwrap(),
            Aplicacion::Descartado(_)
        ));
    }
}
