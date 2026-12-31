//! Migraciones del esquema. Cada entrada de `migraciones()` lleva el `.db` una
//! versión más arriba; la versión actual se guarda en `PRAGMA user_version`.
//!
//! Reglas: **nunca** editar una migración ya publicada; los cambios van en una
//! entrada nueva al final (y se sube `VERSION_ESQUEMA`).

use rusqlite::Connection;

use crate::error::{Error, Resultado};
use crate::modelo::{EstadoTarea, Rol, TipoNotificacion, TipoTarea};

/// Versión del esquema a la que queda un `.db` recién abierto.
pub const VERSION_ESQUEMA: u32 = 19;

/// Una migración por versión, en orden. La posición `i` lleva de la versión `i` a la `i + 1`.
fn migraciones() -> Vec<String> {
    vec![
        // 1 — datos internos de la base (clave/valor).
        "CREATE TABLE meta (
            clave TEXT PRIMARY KEY,
            valor TEXT NOT NULL
        ) STRICT;"
            .to_string(),
        // 2 — usuarios y configuración del proyecto.
        format!(
            "CREATE TABLE usuarios (
                email         TEXT PRIMARY KEY,
                nombre        TEXT NOT NULL,
                apellido      TEXT NOT NULL DEFAULT '',
                rol           TEXT NOT NULL CHECK (rol IN ({roles})),
                fecha_alta    TEXT NOT NULL,
                firma         TEXT,
                firmado_en    TEXT,
                firmado_por   TEXT,
                llave_publica TEXT,
                certificado   TEXT,
                CHECK (email = lower(email))
            ) STRICT;
            CREATE TABLE configuracion_proyecto (
                clave               TEXT PRIMARY KEY,
                valor               TEXT NOT NULL,
                actualizado_por     TEXT NOT NULL,
                fecha_actualizacion TEXT NOT NULL
            ) STRICT;",
            roles = Rol::lista_sql()
        ),
        // 3 — tareas y ediciones pendientes.
        format!(
            "CREATE TABLE tareas (
                id                        TEXT PRIMARY KEY,
                titulo                    TEXT NOT NULL,
                detalles                  TEXT NOT NULL DEFAULT '',
                tipo                      TEXT NOT NULL CHECK (tipo IN ({tipos})),
                tarea_padre_id            TEXT,
                archivo_ruta              TEXT,
                estado                    TEXT NOT NULL CHECK (estado IN ({estados})),
                pendiente_aprobacion      INTEGER NOT NULL DEFAULT 0,
                rama_asociada             TEXT,
                modo_trabajo              TEXT CHECK (modo_trabajo IS NULL OR modo_trabajo = 'rama'),
                modificada                INTEGER NOT NULL DEFAULT 0,
                ultimo_changeset_visto    INTEGER,
                creado_por                TEXT NOT NULL,
                fecha_creacion            TEXT NOT NULL,
                asignado_a                TEXT,
                lider_revision_asignado   TEXT,
                sprint_id                 TEXT,
                backlog_id                TEXT,
                con_fecha                 INTEGER NOT NULL DEFAULT 0,
                fecha_limite              TEXT,
                fecha_completada          TEXT,
                eliminada                 INTEGER NOT NULL DEFAULT 0,
                justificacion_eliminacion TEXT,
                fecha_eliminacion         TEXT,
                motivo_rechazo            TEXT,
                reporte_testing_origen_id TEXT,
                tarea_origen_id           TEXT,
                reaperturas               INTEGER NOT NULL DEFAULT 0
            ) STRICT;
            CREATE INDEX tareas_por_padre ON tareas (tarea_padre_id);
            CREATE INDEX tareas_por_responsable ON tareas (asignado_a);
            CREATE INDEX tareas_por_sprint ON tareas (sprint_id);
            CREATE INDEX tareas_por_backlog ON tareas (backlog_id);
            CREATE TABLE ediciones_pendientes (
                id                TEXT PRIMARY KEY,
                tarea_id          TEXT NOT NULL UNIQUE REFERENCES tareas (id) ON DELETE CASCADE,
                campos_nuevos     TEXT NOT NULL,
                campos_anteriores TEXT NOT NULL,
                motivo            TEXT,
                creado_por        TEXT NOT NULL,
                fecha             TEXT NOT NULL
            ) STRICT;",
            tipos = TipoTarea::lista_sql(),
            estados = EstadoTarea::lista_sql()
        ),
        // 4 — sprints, backlogs y la copia de tareas de cada reporte.
        "CREATE TABLE sprints (
            id                TEXT PRIMARY KEY,
            nombre            TEXT NOT NULL,
            descripcion       TEXT NOT NULL DEFAULT '',
            con_fecha         INTEGER NOT NULL,
            fecha_inicio      TEXT NOT NULL,
            duracion_dias     INTEGER,
            fecha_fin         TEXT,
            cerrado           INTEGER NOT NULL DEFAULT 0,
            fecha_cierre_real TEXT,
            creado_por        TEXT NOT NULL,
            CHECK ((con_fecha = 1 AND duracion_dias > 0 AND fecha_fin IS NOT NULL)
                OR (con_fecha = 0 AND duracion_dias IS NULL AND fecha_fin IS NULL))
        ) STRICT;
        CREATE TABLE reportes_sprint (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            sprint_id TEXT NOT NULL REFERENCES sprints (id) ON DELETE CASCADE,
            fecha     TEXT NOT NULL,
            de_cierre INTEGER NOT NULL DEFAULT 0,
            tareas    TEXT NOT NULL
        ) STRICT;
        CREATE INDEX reportes_por_sprint ON reportes_sprint (sprint_id);"
            .to_string(),
        // 5 — commits y préstamos, notificaciones, documentos, chat y las tablas
        // locales por usuario (leídos del chat, chats eliminados, huellas vistas).
        format!(
            "CREATE TABLE commits (
                id          TEXT PRIMARY KEY,
                tarea_id    TEXT NOT NULL REFERENCES tareas (id) ON DELETE CASCADE,
                hash        TEXT NOT NULL,
                mensaje     TEXT NOT NULL,
                descripcion TEXT,
                tipo        TEXT CHECK (tipo IS NULL OR tipo IN ({tipos})),
                autor       TEXT NOT NULL,
                fecha       TEXT NOT NULL,
                UNIQUE (tarea_id, hash)
            ) STRICT;
            CREATE TABLE cambios_prestados (
                id               TEXT PRIMARY KEY,
                tarea_id         TEXT NOT NULL REFERENCES tareas (id) ON DELETE CASCADE,
                origen_id        TEXT NOT NULL,
                hash             TEXT,
                autor            TEXT NOT NULL,
                fecha            TEXT NOT NULL,
                archivos         TEXT NOT NULL,
                archivos_tocados TEXT NOT NULL DEFAULT '[]',
                quitado_en       TEXT,
                quitado_por      TEXT,
                CHECK ((quitado_en IS NULL) = (quitado_por IS NULL))
            ) STRICT;
            CREATE INDEX prestamos_por_tarea ON cambios_prestados (tarea_id);
            CREATE TABLE notificaciones (
                id         TEXT PRIMARY KEY,
                tipo       TEXT NOT NULL CHECK (tipo IN ({tipos_notificacion})),
                para       TEXT NOT NULL,
                titulo     TEXT NOT NULL,
                cuerpo     TEXT NOT NULL DEFAULT '',
                leida      INTEGER NOT NULL DEFAULT 0,
                fecha      TEXT NOT NULL,
                tarea_id   TEXT,
                accionable INTEGER NOT NULL DEFAULT 0
            ) STRICT;
            CREATE INDEX notificaciones_por_destinatario ON notificaciones (para);
            CREATE TABLE documentos (
                id         TEXT PRIMARY KEY,
                nombre     TEXT NOT NULL,
                tamano     INTEGER NOT NULL CHECK (tamano >= 0),
                subido_por TEXT NOT NULL,
                fecha      TEXT NOT NULL,
                pendiente  INTEGER NOT NULL DEFAULT 0,
                ruta       TEXT NOT NULL UNIQUE
            ) STRICT;
            CREATE TABLE grupos_chat (
                id         TEXT PRIMARY KEY,
                nombre     TEXT NOT NULL,
                miembros   TEXT NOT NULL,
                creado_por TEXT NOT NULL,
                fecha      TEXT NOT NULL
            ) STRICT;
            CREATE TABLE mensajes_chat (
                id    TEXT PRIMARY KEY,
                de    TEXT NOT NULL,
                para  TEXT NOT NULL,
                texto TEXT NOT NULL,
                fecha TEXT NOT NULL
            ) STRICT;
            CREATE INDEX mensajes_por_destino ON mensajes_chat (para);
            CREATE INDEX mensajes_por_autor ON mensajes_chat (de);
            CREATE TABLE chat_leidos (
                mensaje_id TEXT NOT NULL REFERENCES mensajes_chat (id) ON DELETE CASCADE,
                usuario    TEXT NOT NULL,
                PRIMARY KEY (mensaje_id, usuario)
            ) STRICT;
            CREATE TABLE chats_eliminados (
                usuario      TEXT NOT NULL,
                conversacion TEXT NOT NULL,
                desde        TEXT NOT NULL,
                PRIMARY KEY (usuario, conversacion)
            ) STRICT;
            CREATE TABLE paneles_vistos (
                usuario TEXT NOT NULL,
                panel   TEXT NOT NULL,
                huella  TEXT NOT NULL,
                PRIMARY KEY (usuario, panel)
            ) STRICT;",
            tipos = TipoTarea::lista_sql(),
            tipos_notificacion = TipoNotificacion::lista_sql()
        ),
        // 6 — eventos de `ops/` ya aplicados a esta base (issue #91). Local: cada
        // máquina anota los suyos para no aplicar dos veces el mismo.
        "CREATE TABLE eventos_aplicados (
            id          TEXT PRIMARY KEY,
            aplicado_en TEXT NOT NULL
        ) STRICT;"
            .to_string(),
        // 7 — changeset del merge en `cambios_prestados` para merge sustractivo (issue #108).
        "ALTER TABLE cambios_prestados ADD COLUMN changeset_merge INTEGER;".to_string(),
        // 8 — changeset de limpieza en `cambios_prestados` tras eliminar tocados (issue #109).
        "ALTER TABLE cambios_prestados ADD COLUMN changeset_limpio INTEGER;".to_string(),
        // 9 — marca de última activación/reanudación de trabajo en la tarea (#117).
        "ALTER TABLE tareas ADD COLUMN actividad_desde TEXT;".to_string(),
        // 10 — tarea roja por check-ins directos en `/main` o `/main/dev` (#225).
        // `cambios_directos` viaja por `ops/`; `changesets_revisados` es local: los
        // changesets de esas ramas que ya se vio que son destino de un merge.
        "CREATE TABLE cambios_directos (
            tarea_id             TEXT PRIMARY KEY REFERENCES tareas (id) ON DELETE CASCADE,
            rama                 TEXT NOT NULL,
            detectado            TEXT NOT NULL,
            changesets           TEXT NOT NULL,
            rama_traslado        TEXT,
            changesets_reversion TEXT NOT NULL DEFAULT '[]',
            trasladado_en        TEXT,
            trasladado_por       TEXT
        ) STRICT;
        CREATE TABLE changesets_revisados (
            rama      TEXT NOT NULL,
            changeset INTEGER NOT NULL,
            PRIMARY KEY (rama, changeset)
        ) STRICT;"
            .to_string(),
        // 11 — bandeja de salida hacia el servidor de Supabase (#238). Local: los eventos de esta
        // máquina que todavía no subieron a `eventos` del servidor. Se suben en orden (`rowid`) y se
        // borran al confirmarse; sin internet esperan aquí aunque se cierre la app.
        "CREATE TABLE bandeja_salida (
            id                TEXT PRIMARY KEY,
            proyecto_servidor TEXT NOT NULL,
            tipo              TEXT NOT NULL,
            tarea_id          TEXT,
            payload           TEXT NOT NULL,
            creado_en         TEXT NOT NULL,
            intentos          INTEGER NOT NULL DEFAULT 0,
            ultimo_error      TEXT
        ) STRICT;"
            .to_string(),
        // 12 — eventos que el servidor rechazó de forma definitiva (sin permiso por el rol, #247):
        // se apartan de `bandeja_salida` para no frenar a los demás (#238).
        "CREATE TABLE bandeja_rechazados (
            id                TEXT PRIMARY KEY,
            proyecto_servidor TEXT NOT NULL,
            tipo              TEXT NOT NULL,
            tarea_id          TEXT,
            payload           TEXT NOT NULL,
            creado_en         TEXT NOT NULL,
            motivo            TEXT NOT NULL,
            rechazado_en      TEXT NOT NULL
        ) STRICT;"
            .to_string(),
        // 13 — copia local de los eventos del servidor de Supabase (#239), tal como llegan de la tabla
        // `eventos`: `orden` es el del servidor (lo que se pide la próxima vez: "lo nuevo desde X") y
        // `usuario` el correo del autor. Qué eventos ya se aplicaron sigue en `eventos_aplicados`.
        "CREATE TABLE eventos_servidor (
            orden             INTEGER PRIMARY KEY,
            id                TEXT NOT NULL UNIQUE,
            proyecto_servidor TEXT NOT NULL,
            tipo              TEXT NOT NULL,
            tarea_id          TEXT,
            usuario           TEXT NOT NULL,
            payload           TEXT NOT NULL,
            recibido_en       TEXT NOT NULL
        ) STRICT;"
            .to_string(),
        // 14 — sin firmas (#243): los roles los da el servidor (`miembros`, #241) y la tabla `usuarios`
        // es su copia. Se quitan la firma del rol y la llave/certificado de los Líderes.
        "ALTER TABLE usuarios DROP COLUMN firma;
         ALTER TABLE usuarios DROP COLUMN firmado_en;
         ALTER TABLE usuarios DROP COLUMN firmado_por;
         ALTER TABLE usuarios DROP COLUMN llave_publica;
         ALTER TABLE usuarios DROP COLUMN certificado;"
            .to_string(),
        // 15 — ramas hijas de dev creadas fuera de BranchBoard (#283): qué tarea se creó para cada
        // rama y cuándo se detectó, para desempatar si dos máquinas la importan a la vez.
        "CREATE TABLE ramas_importadas (
            rama      TEXT PRIMARY KEY,
            tarea_id  TEXT NOT NULL,
            detectado TEXT NOT NULL
        ) STRICT;"
            .to_string(),
        // 16 — último reporte de archivos pendientes por persona y equipo.
        "CREATE TABLE actividad_pendiente (
            usuario TEXT NOT NULL,
            origen TEXT NOT NULL,
            rama TEXT NOT NULL,
            archivos TEXT NOT NULL,
            observado_en TEXT NOT NULL,
            PRIMARY KEY (usuario, origen)
        ) STRICT;".to_string(),
        // 17 — comentarios de las tareas; `ia` es el nombre de la IA que lo escribió por MCP.
        "CREATE TABLE comentarios_tarea (
            id       TEXT PRIMARY KEY,
            tarea_id TEXT NOT NULL REFERENCES tareas (id) ON DELETE CASCADE,
            autor    TEXT NOT NULL,
            texto    TEXT NOT NULL,
            fecha    TEXT NOT NULL,
            ia       TEXT
        ) STRICT;
        CREATE INDEX comentarios_por_tarea ON comentarios_tarea (tarea_id, fecha);"
            .to_string(),
        // 18 — chat (#336): menciones y respuestas en el mensaje; fijados, reacciones y entradas o
        // salidas de grupos (compartidas, gana el cambio con la `fecha` más nueva) y conversaciones
        // silenciadas (local por usuario; `hasta` nulo = siempre).
        "ALTER TABLE mensajes_chat ADD COLUMN menciones TEXT NOT NULL DEFAULT '[]';
        ALTER TABLE mensajes_chat ADD COLUMN responde_a TEXT;
        CREATE TABLE chat_fijados (
            mensaje_id TEXT PRIMARY KEY REFERENCES mensajes_chat (id) ON DELETE CASCADE,
            fijado     INTEGER NOT NULL,
            por        TEXT NOT NULL,
            fecha      TEXT NOT NULL
        ) STRICT;
        CREATE TABLE chat_reacciones (
            mensaje_id TEXT NOT NULL REFERENCES mensajes_chat (id) ON DELETE CASCADE,
            usuario    TEXT NOT NULL,
            emoji      TEXT NOT NULL,
            activa     INTEGER NOT NULL,
            fecha      TEXT NOT NULL,
            PRIMARY KEY (mensaje_id, usuario, emoji)
        ) STRICT;
        CREATE TABLE chat_miembros (
            grupo_id TEXT NOT NULL REFERENCES grupos_chat (id) ON DELETE CASCADE,
            usuario  TEXT NOT NULL,
            dentro   INTEGER NOT NULL,
            fecha    TEXT NOT NULL,
            PRIMARY KEY (grupo_id, usuario)
        ) STRICT;
        CREATE TABLE chats_silenciados (
            usuario      TEXT NOT NULL,
            conversacion TEXT NOT NULL,
            hasta        TEXT,
            PRIMARY KEY (usuario, conversacion)
        ) STRICT;"
            .to_string(),
        // 19 — Notificaciones que cada quien quitó de su campana. La fila se queda: su `id` evita que
        // vuelva a crearse al repetir un evento, y su `rowid` es la marca de los avisos de Windows.
        "ALTER TABLE notificaciones ADD COLUMN eliminada INTEGER NOT NULL DEFAULT 0;".to_string(),
    ]
}

pub fn version(conexion: &Connection) -> rusqlite::Result<u32> {
    conexion.pragma_query_value(None, "user_version", |f| f.get(0))
}

/// Aplica las migraciones que le falten al `.db`. Cada una va en su propia
/// transacción: si falla, el `.db` queda en la versión anterior, intacto.
pub fn aplicar(conexion: &mut Connection) -> Resultado<()> {
    let actual = version(conexion)?;
    if actual > VERSION_ESQUEMA {
        return Err(Error::BaseDatos(format!(
            "La base de datos es de una versión más nueva de BranchBoard (esquema {actual}, esta app maneja hasta {VERSION_ESQUEMA}). Actualiza la app."
        )));
    }
    for (i, sql) in migraciones().iter().enumerate().skip(actual as usize) {
        let tx = conexion.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as u32)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_version_coincide_con_la_lista() {
        assert_eq!(migraciones().len() as u32, VERSION_ESQUEMA);
    }

    #[test]
    fn rechaza_un_db_de_una_version_mas_nueva() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", VERSION_ESQUEMA + 1)
            .unwrap();
        assert!(aplicar(&mut c).is_err());
    }

    #[test]
    fn aplicar_dos_veces_no_falla() {
        let mut c = Connection::open_in_memory().unwrap();
        aplicar(&mut c).unwrap();
        aplicar(&mut c).unwrap();
        assert_eq!(version(&c).unwrap(), VERSION_ESQUEMA);
    }
}
