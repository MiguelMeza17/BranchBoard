//! Chequeo de rol en cada comando (issue #87). Ver "Roles y permisos" en
//! SEGURIDAD.md y la tabla "Contrato con el frontend" en BACKEND.md.
//!
//! El frontend esconde lo que un rol no puede hacer, pero eso no protege nada:
//! cualquiera puede llamar a un comando saltándose la interfaz. Por eso cada
//! comando que depende del rol empieza con `estado.exigir_permiso("comando")?`,
//! y los roles de cada comando están **todos en una sola tabla**, [`PERMISOS`].
//! Un comando que no está en la tabla se niega siempre.
//!
//! Lo que depende de la tarea concreta (ej. "solo el creador puede editar su
//! tarea pendiente") lo revisa cada comando después, con el usuario que devuelve
//! `exigir_permiso`.

use rusqlite::Connection;
use serde::Serialize;

use crate::db::usuarios;
use crate::error::{Error, Resultado};
use crate::modelo::{normalizar_email, Rol};

/// Quién puede usar un comando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acceso {
    /// No depende de un proyecto ni de un rol (ej. buscar actualizaciones).
    Libre,
    /// Solo estos roles (rol verificado por la firma, ver `firmas`).
    Roles(&'static [Rol]),
}

pub const TODOS: &[Rol] = Rol::TODOS;
pub const LIDER_O_ADMIN: &[Rol] = &[Rol::Administrador, Rol::Lider];
pub const LIDER_O_DESARROLLADOR: &[Rol] = &[Rol::Lider, Rol::Desarrollador];
pub const SOLO_ADMIN: &[Rol] = &[Rol::Administrador];

/// Todos los comandos de Tauri y quién puede usarlos. Al agregar un comando a
/// `lib.rs` hay que agregarlo aquí (una prueba lo exige).
pub const PERMISOS: &[(&str, Acceso)] = &[
    ("diff_rama", Acceso::Roles(LIDER_O_ADMIN)),
    ("diff_changeset", Acceso::Roles(TODOS)),
    ("diff_archivo", Acceso::Roles(TODOS)),
    ("ping", Acceso::Libre),
    // Encender el servidor MCP (#315) es de la app; cada herramienta revisa el rol.
    ("estado_avisos", Acceso::Libre),
    ("guardar_avisos", Acceso::Libre),
    ("probar_aviso", Acceso::Libre),
    ("tomar_destino_aviso", Acceso::Libre),
    ("estado_mcp", Acceso::Libre),
    ("activar_mcp", Acceso::Libre),
    ("renovar_clave_mcp", Acceso::Libre),
    ("solo_lectura_mcp", Acceso::Libre),
    ("hay_operacion_en_curso", Acceso::Libre),
    ("cerrar_proyecto", Acceso::Libre),
    ("elegir_carpeta", Acceso::Libre),
    ("elegir_archivos", Acceso::Libre),
    ("elegir_carpeta_nueva", Acceso::Libre),
    ("estado_warp", Acceso::Libre),
    ("alternar_warp", Acceso::Libre),
    ("instalar_warp", Acceso::Libre),
    // Cuenta de BranchBoard en Supabase (#236): antes de entrar a un proyecto, sin rol.
    ("registrar_cuenta", Acceso::Libre),
    ("iniciar_sesion_branchboard", Acceso::Libre),
    ("sesion_branchboard", Acceso::Libre),
    ("cerrar_sesion_branchboard", Acceso::Libre),
    ("estado_cm", Acceso::Libre),
    ("instalar_cm", Acceso::Libre),
    ("sesion_unity_vc", Acceso::Libre),
    ("iniciar_sesion_unity_vc", Acceso::Libre),
    ("reconectar_unity_vc", Acceso::Libre),
    ("cerrar_sesion_unity_vc", Acceso::Libre),
    ("listar_workspaces_locales", Acceso::Libre),
    ("listar_tus_proyectos", Acceso::Libre),
    ("listar_proyectos_servidor", Acceso::Libre),
    ("clonar_proyecto", Acceso::Libre),
    ("crear_proyecto", Acceso::Libre),
    ("traer_proyecto", Acceso::Libre),
    ("abrir_unity_cloud", Acceso::Libre),
    ("entrar_a_proyecto", Acceso::Libre),
    // Proyectos en el servidor (#240): listar es de la cuenta; vincular, del proyecto abierto.
    ("listar_proyectos_del_servidor", Acceso::Libre),
    ("vincular_proyecto_servidor", Acceso::Roles(TODOS)),
    ("buscar_actualizacion", Acceso::Libre),
    ("instalar_actualizacion", Acceso::Libre),
    ("listar_backups", Acceso::Roles(SOLO_ADMIN)),
    ("restaurar_backup", Acceso::Roles(SOLO_ADMIN)),
    ("sincronizar_eventos", Acceso::Roles(TODOS)),
    ("revisar_actualizaciones", Acceso::Roles(TODOS)),
    ("eventos_por_subir", Acceso::Libre),
    // Usuarios (issue #90). El detalle de quién cambia a quién está en `identidad::equipo`.
    ("listar_usuarios", Acceso::Roles(TODOS)),
    ("crear_usuario", Acceso::Roles(LIDER_O_ADMIN)),
    // Quien pide acceso todavía no tiene rol; el servidor solo le deja tocar su solicitud.
    ("solicitar_acceso", Acceso::Libre),
    ("retirar_solicitud_acceso", Acceso::Libre),
    ("listar_solicitudes_acceso", Acceso::Roles(LIDER_O_ADMIN)),
    ("aprobar_solicitud_acceso", Acceso::Roles(LIDER_O_ADMIN)),
    ("rechazar_solicitud_acceso", Acceso::Roles(LIDER_O_ADMIN)),
    ("cambiar_rol", Acceso::Roles(LIDER_O_ADMIN)),
    ("eliminar_usuario", Acceso::Roles(LIDER_O_ADMIN)),
    // Tareas (issues #95, #96, #97, #98). El detalle de quién puede editar, tomar o asignar qué tarea está en `tareas`.
    ("listar_tareas", Acceso::Roles(TODOS)),
    ("crear_tarea", Acceso::Roles(TODOS)),
    ("crear_tarea_con_subtareas", Acceso::Roles(TODOS)),
    ("editar_tarea", Acceso::Roles(TODOS)),
    ("mover_tarea", Acceso::Roles(TODOS)),
    ("tomar_tarea", Acceso::Roles(TODOS)),
    ("asignar_tarea", Acceso::Roles(LIDER_O_ADMIN)),
    ("desasignar_tarea", Acceso::Roles(TODOS)),
    ("quitar_responsable", Acceso::Roles(LIDER_O_ADMIN)),
    ("cambiar_estado", Acceso::Roles(TODOS)),
    ("borrar_progreso", Acceso::Roles(TODOS)),
    ("reabrir_tarea", Acceso::Roles(TODOS)),
    ("aprobar_tarea", Acceso::Roles(LIDER_O_ADMIN)),
    ("aprobar_tareas", Acceso::Roles(LIDER_O_ADMIN)),
    ("editar_y_aprobar_tarea", Acceso::Roles(LIDER_O_ADMIN)),
    ("advertir_tarea_pendiente", Acceso::Roles(LIDER_O_ADMIN)),
    ("listar_ediciones_pendientes", Acceso::Roles(TODOS)),
    ("proponer_edicion", Acceso::Roles(TODOS)),
    ("aprobar_modificacion", Acceso::Roles(LIDER_O_ADMIN)),
    ("aprobar_modificaciones", Acceso::Roles(LIDER_O_ADMIN)),
    ("rechazar_modificacion", Acceso::Roles(LIDER_O_ADMIN)),
    ("listar_papelera", Acceso::Roles(TODOS)),
    ("eliminar_tarea", Acceso::Roles(TODOS)),
    ("eliminar_definitivamente", Acceso::Roles(TODOS)),
    ("vaciar_papelera", Acceso::Roles(TODOS)),
    ("restaurar_tarea", Acceso::Roles(LIDER_O_ADMIN)),
    ("comentar_tarea", Acceso::Roles(TODOS)),
    ("listar_comentarios", Acceso::Roles(TODOS)),
    ("cambios_pendientes", Acceso::Roles(TODOS)),
    ("preparar_descartar_pendientes", Acceso::Roles(TODOS)),
    ("descartar_pendientes", Acceso::Roles(TODOS)),
    ("listar_actividad_pendiente", Acceso::Roles(TODOS)),
    ("cambiar_a_rama_tarea", Acceso::Roles(TODOS)),
    ("llevar_cambios_a_tarea", Acceso::Roles(TODOS)),
    // Cambios guardados para después (shelve): solo los de la propia cuenta.
    ("cambios_guardados", Acceso::Roles(TODOS)),
    ("guardar_cambios", Acceso::Roles(TODOS)),
    ("recuperar_cambios", Acceso::Roles(TODOS)),
    ("descartar_guardados", Acceso::Roles(TODOS)),
    ("cambios_entrantes", Acceso::Roles(TODOS)),
    ("unir_cambios_entrantes", Acceso::Roles(TODOS)),
    ("hacer_checkin", Acceso::Roles(TODOS)),
    ("preparar_eliminar_checkin", Acceso::Roles(TODOS)),
    ("eliminar_checkin", Acceso::Roles(TODOS)),
    ("crear_rama_desde_espera", Acceso::Roles(TODOS)),
    ("listar_cambios_prestados", Acceso::Roles(TODOS)),
    ("traer_cambios", Acceso::Roles(TODOS)),
    ("devolver_cambios_prestados", Acceso::Roles(TODOS)),
    ("eliminar_cambios_ajenos", Acceso::Roles(TODOS)),
    // Tarea roja por check-ins directos en main/dev (#225): solo Líder o Administrador.
    ("trasladar_cambios_directos", Acceso::Roles(LIDER_O_ADMIN)),
    ("volver_a_dev", Acceso::Roles(TODOS)),
    // Revisión (issue #107). `autorizar_merge` y `rechazar_revision` los puede usar
    // también quien tiene a cargo la tarea padre de una subtarea; `tareas` lo revisa.
    ("asignar_revision", Acceso::Roles(LIDER_O_ADMIN)),
    ("autorizar_merge", Acceso::Roles(TODOS)),
    ("logs_unity_para_terminar", Acceso::Roles(TODOS)),
    ("rechazar_revision", Acceso::Roles(TODOS)),
    ("listar_commits", Acceso::Roles(TODOS)),
    ("abrir_en_unity", Acceso::Roles(TODOS)),
    // Archivos de una tarea: guardar, solo quien la tiene a cargo (`recursos` lo revisa).
    ("revisar_recursos", Acceso::Roles(TODOS)),
    ("listar_assets", Acceso::Roles(TODOS)),
    ("buscar_assets", Acceso::Roles(TODOS)),
    ("miniatura_recurso", Acceso::Roles(TODOS)),
    ("ruta_para_ver", Acceso::Roles(TODOS)),
    ("leer_script", Acceso::Roles(TODOS)),
    ("clases_de_script", Acceso::Roles(TODOS)),
    ("onda_audio", Acceso::Roles(TODOS)),
    ("partes_modelo", Acceso::Roles(TODOS)),
    ("recursos_de_tarea", Acceso::Roles(TODOS)),
    ("asignar_recurso", Acceso::Roles(TODOS)),
    // Solo cambia el workspace propio y abre Unity VC; quién puede autorizar ya lo revisó `autorizar_merge` (#207).
    ("abrir_resolucion_conflicto", Acceso::Roles(TODOS)),
    ("listar_sprints", Acceso::Roles(TODOS)),
    ("crear_sprint", Acceso::Roles(LIDER_O_ADMIN)),
    ("asignar_tarea_a_sprint", Acceso::Roles(LIDER_O_ADMIN)),
    ("asignar_tarea_a_backlog", Acceso::Roles(LIDER_O_ADMIN)),
    ("asignar_backlog_a_sprint", Acceso::Roles(LIDER_O_ADMIN)),
    ("cerrar_sprint", Acceso::Roles(SOLO_ADMIN)),
    ("datos_avance_sprint", Acceso::Roles(TODOS)),
    ("datos_avance_backlog", Acceso::Roles(TODOS)),
    ("datos_avance_general", Acceso::Roles(TODOS)),
    ("obtener_notificaciones", Acceso::Roles(TODOS)),
    ("marcar_leida", Acceso::Roles(TODOS)),
    ("desmarcar_leida", Acceso::Roles(TODOS)),
    ("marcar_todas_leidas", Acceso::Roles(TODOS)),
    ("eliminar_notificacion", Acceso::Roles(TODOS)),
    ("eliminar_notificaciones_leidas", Acceso::Roles(TODOS)),
    ("enviar_mensaje", Acceso::Roles(TODOS)),
    ("solicitar_accion_bd", Acceso::Roles(LIDER_O_DESARROLLADOR)),
    ("obtener_chat", Acceso::Roles(TODOS)),
    ("conversaciones_sin_leer", Acceso::Roles(TODOS)),
    ("enviar_chat", Acceso::Roles(TODOS)),
    ("crear_grupo_chat", Acceso::Roles(TODOS)),
    ("marcar_chat_leido", Acceso::Roles(TODOS)),
    ("eliminar_chat", Acceso::Roles(TODOS)),
    ("silenciar_chat", Acceso::Roles(TODOS)),
    ("quitar_silencio_chat", Acceso::Roles(TODOS)),
    ("fijar_mensaje_chat", Acceso::Roles(TODOS)),
    ("reaccionar_chat", Acceso::Roles(TODOS)),
    ("salir_grupo_chat", Acceso::Roles(TODOS)),
    ("agregar_a_grupo_chat", Acceso::Roles(TODOS)),
    ("listar_documentos", Acceso::Roles(TODOS)),
    ("subir_documentos", Acceso::Roles(TODOS)),
    ("aprobar_documento", Acceso::Roles(LIDER_O_ADMIN)),
    ("eliminar_documento", Acceso::Roles(LIDER_O_ADMIN)),
    ("abrir_documento", Acceso::Roles(TODOS)),
    ("obtener_configuracion_proyecto", Acceso::Roles(TODOS)),
    ("renombrar_proyecto", Acceso::Roles(SOLO_ADMIN)),
    ("eliminar_proyecto", Acceso::Roles(SOLO_ADMIN)),
    // Proyectos sin Unity VC (`proyecto_local`).
    ("crear_proyecto_local", Acceso::Libre),
    // Proyectos sin Unity VC en el servidor (#240): todavía no hay proyecto ni rol.
    ("crear_proyecto_servidor", Acceso::Libre),
    ("abrir_proyecto_servidor", Acceso::Libre),
    // Subir al servidor un proyecto que ya existía (#245): solo su Administrador.
    ("subir_proyecto_al_servidor", Acceso::Roles(SOLO_ADMIN)),
    ("proyecto_en_el_servidor", Acceso::Roles(TODOS)),
    ("abrir_proyecto_local", Acceso::Libre),
    ("listar_proyectos_locales", Acceso::Libre),
    ("importar_proyecto_local", Acceso::Libre),
    ("exportar_proyecto_local", Acceso::Roles(SOLO_ADMIN)),
    (
        "actualizar_configuracion_proyecto",
        Acceso::Roles(SOLO_ADMIN),
    ),
    ("subir_imagen_proyecto", Acceso::Roles(SOLO_ADMIN)),
    ("marcar_visto", Acceso::Roles(TODOS)),
    ("obtener_vistos", Acceso::Roles(TODOS)),
];

/// Quién puede usar `comando`; `None` si no está en la tabla.
pub fn acceso(comando: &str) -> Option<Acceso> {
    PERMISOS
        .iter()
        .find(|(nombre, _)| *nombre == comando)
        .map(|(_, acceso)| *acceso)
}

/// La persona que está usando la app y su rol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsuarioActual {
    pub email: String,
    pub rol: Rol,
}

/// Busca a `email` en la tabla `usuarios` (la copia de `miembros` del servidor, #241). Sin fila no
/// puede usar nada. Desde #243 no hay firmas: los roles los hace cumplir el servidor (#234, #247).
pub fn usuario_actual(c: &Connection, email: &str) -> Resultado<UsuarioActual> {
    let email = normalizar_email(email);
    let fila = usuarios::buscar(c, &email)?.ok_or(Error::SinPermiso)?;
    Ok(UsuarioActual {
        email,
        rol: fila.rol,
    })
}

/// `Ok` si `usuario` puede usar `comando` según [`PERMISOS`].
pub fn exigir(comando: &str, usuario: &UsuarioActual) -> Resultado<()> {
    match acceso(comando) {
        Some(Acceso::Libre) => Ok(()),
        Some(Acceso::Roles(roles)) if roles.contains(&usuario.rol) => Ok(()),
        _ => Err(Error::SinPermiso),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::usuarios::Usuario;
    use crate::db::Db;

    fn fila(email: &str, rol: Rol) -> Usuario {
        Usuario {
            email: email.into(),
            nombre: "N".into(),
            apellido: "A".into(),
            rol,
            fecha_alta: "2026-11-10".into(),
        }
    }

    /// Base con un Administrador y un Tester (la copia de `miembros` del servidor).
    fn proyecto() -> Db {
        let db = Db::en_memoria().unwrap();
        let c = db.conexion();
        usuarios::insertar(c, &fila("admin@virustf.dev", Rol::Administrador)).unwrap();
        usuarios::insertar(c, &fila("tester@virustf.dev", Rol::Tester)).unwrap();
        db
    }

    #[test]
    fn el_rol_sale_de_la_tabla_usuarios() {
        let db = proyecto();
        let c = db.conexion();
        let admin = usuario_actual(c, "Admin@VirusTF.dev").unwrap();
        assert_eq!(admin.rol, Rol::Administrador);
        assert_eq!(admin.email, "admin@virustf.dev");
        // Fuera del proyecto: nada.
        assert_eq!(
            usuario_actual(c, "nadie@virustf.dev").unwrap_err().codigo(),
            "sin_permiso"
        );
    }

    #[test]
    fn exigir_aplica_la_tabla() {
        let db = proyecto();
        let c = db.conexion();
        let admin = usuario_actual(c, "admin@virustf.dev").unwrap();
        let tester = usuario_actual(c, "tester@virustf.dev").unwrap();

        assert!(exigir("restaurar_backup", &admin).is_ok());
        let error = exigir("restaurar_backup", &tester).unwrap_err();
        assert_eq!(error.codigo(), "sin_permiso");
        assert!(exigir("ping", &tester).is_ok());
        // Un comando que no está en la tabla se niega, también al Administrador.
        assert!(exigir("comando_inventado", &admin).is_err());
    }

    /// Los comandos registrados en `lib.rs` (`generate_handler!`).
    fn comandos_registrados() -> Vec<String> {
        let fuente = include_str!("../lib.rs");
        let lista = fuente
            .split("generate_handler![")
            .nth(1)
            .and_then(|resto| resto.split(']').next())
            .expect("lib.rs debe tener generate_handler![...]");
        lista
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| c.rsplit("::").next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn todo_comando_registrado_esta_en_la_tabla_y_al_reves() {
        let registrados = comandos_registrados();
        assert!(registrados.len() >= PERMISOS.len());
        for comando in &registrados {
            assert!(
                acceso(comando).is_some(),
                "falta `{comando}` en identidad::permisos::PERMISOS"
            );
        }
        for (comando, _) in PERMISOS {
            assert!(
                registrados.iter().any(|r| r == comando),
                "`{comando}` está en PERMISOS pero no en lib.rs"
            );
        }
    }
}
