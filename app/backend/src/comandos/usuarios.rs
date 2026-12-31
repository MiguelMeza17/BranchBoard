//! Pantalla Usuarios (issues #90 y #241): listar, agregar (o invitar), cambiar de rol y quitar.
//!
//! Con el proyecto en el servidor todo va por `identidad::equipo_servidor`: los roles los cambian las
//! funciones del servidor y la tabla `usuarios` es su copia. Desde #243 no hay firmas, así que un
//! proyecto que todavía va por Drive/OneDrive (sin `proyecto_servidor_id`) solo **lista** su equipo:
//! para cambiarlo hay que pasarlo al servidor (#245). Ya no existe "confirmar usuario".

use tauri::State;

use crate::comandos::documentos::proyecto_en_servidor;
use crate::db::usuarios::{self, Usuario};
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::identidad::equipo::{self, UsuarioVisible};
use crate::identidad::equipo_servidor::{self as servidor, EnSupabase};
use crate::modelo::{hoy_local, Rol};
use crate::servidor::pat::{Llavero, LlaveroSistema};
use crate::supabase::solicitudes::{self, SolicitudAcceso};
use crate::supabase::{ClienteSupabase, Entorno};

/// Con el proyecto en el servidor (#241), corre `f` con el equipo remoto y la función que guarda la copia
/// local; si no, `None`. La red va fuera del bloqueo de la base.
fn en_servidor<T, L: Llavero>(
    estado: &AppState,
    cliente: &ClienteSupabase<L>,
    comando: &str,
    f: impl FnOnce(&EnSupabase<'_, L>, &dyn Fn(&[Usuario]) -> Resultado<()>, Rol) -> Resultado<T>,
) -> Option<Resultado<T>> {
    let proyecto = match proyecto_en_servidor(estado) {
        Ok(Some(p)) => p,
        Ok(None) => return None,
        Err(e) => return Some(Err(e)),
    };
    Some((|| {
        let remoto = EnSupabase {
            cliente,
            proyecto: &proyecto,
        };
        let guardar = |filas: &[Usuario]| {
            estado.con_db(|db| {
                if crate::supabase::proyectos::proyecto_guardado(db.conexion())?.as_deref()
                    != Some(proyecto.as_str())
                {
                    return Err(Error::Validacion(
                        "El proyecto abierto cambió durante la operación".into(),
                    ));
                }
                usuarios::reemplazar_todos(db.conexion(), filas)
            })
        };
        // Sin la copia local al día (primera vez en esta PC, o el rol cambió en el servidor) se rehace y
        // se vuelve a revisar una vez. El servidor igual revisa todo lo que se le pide.
        let yo = match estado.exigir_permiso(comando) {
            Err(Error::SinPermiso) => {
                servidor::refrescar(&remoto, guardar)?;
                estado.exigir_permiso(comando)?
            }
            otro => otro?,
        };
        f(&remoto, &guardar, yo.rol)
    })())
}

/// Sin servidor (proyecto por Drive/OneDrive) el equipo ya no se cambia (#243).
fn solo_con_servidor() -> Error {
    Error::Validacion(
        "Para cambiar el equipo de este proyecto, primero pásalo al servidor de BranchBoard".into(),
    )
}

/// Todos los del proyecto. Sin correos para quien no es Líder ni Administrador.
// Red o `cm`: corre en un hilo aparte para no congelar la ventana (un comando síncrono de Tauri
// corre en el hilo principal).
#[tauri::command(async)]
pub fn listar_usuarios(estado: State<'_, AppState>) -> Resultado<Vec<UsuarioVisible>> {
    listar_en(
        &estado,
        &ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema),
    )
}

pub fn listar_en<L: Llavero>(
    estado: &AppState,
    cliente: &ClienteSupabase<L>,
) -> Resultado<Vec<UsuarioVisible>> {
    // Recién creado y sin subir, el servidor aún no lo conoce y respondería un equipo vacío: guardarlo
    // dejaría sin rol a quien lo creó.
    if estado
        .con_db(|db| Ok(crate::proyecto_servidor::pendientes::leer(db.conexion())?.is_some()))?
    {
        let yo = estado.exigir_permiso("listar_usuarios")?;
        return estado.con_db(|db| equipo::listar_para(db.conexion(), yo.rol, Some(&yo.email)));
    }
    if let Some(r) = en_servidor(
        estado,
        cliente,
        "listar_usuarios",
        |remoto, guardar, rol| {
            servidor::listar(
                remoto,
                guardar,
                || {
                    // El refresco puede haber cambiado el rol propio o quitado nuestra membresía.
                    let yo = estado.exigir_permiso("listar_usuarios")?;
                    estado.con_db(|db| equipo::listar_para(db.conexion(), yo.rol, Some(&yo.email)))
                },
                rol,
            )
        },
    ) {
        return r;
    }
    let yo = estado.exigir_permiso("listar_usuarios")?;
    estado.con_db(|db| equipo::listar_para(db.conexion(), yo.rol, Some(&yo.email)))
}

// Red o `cm`: corre en un hilo aparte para no congelar la ventana (un comando síncrono de Tauri
// corre en el hilo principal).
#[tauri::command(async)]
pub fn crear_usuario(estado: State<'_, AppState>, email: String, rol: Rol) -> Resultado<Usuario> {
    crear_en(
        &estado,
        &ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema),
        &email,
        rol,
    )
}

pub fn crear_en<L: Llavero>(
    estado: &AppState,
    cliente: &ClienteSupabase<L>,
    email: &str,
    rol: Rol,
) -> Resultado<Usuario> {
    en_servidor(estado, cliente, "crear_usuario", |remoto, guardar, _| {
        servidor::crear(remoto, guardar, email, rol, &hoy_local())
    })
    .unwrap_or_else(|| Err(solo_con_servidor()))
}

// Red o `cm`: corre en un hilo aparte para no congelar la ventana (un comando síncrono de Tauri
// corre en el hilo principal).
#[tauri::command(async)]
pub fn cambiar_rol(estado: State<'_, AppState>, email: String, rol: Rol) -> Resultado<()> {
    cambiar_rol_en(
        &estado,
        &ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema),
        &email,
        rol,
    )
}

pub fn cambiar_rol_en<L: Llavero>(
    estado: &AppState,
    cliente: &ClienteSupabase<L>,
    email: &str,
    rol: Rol,
) -> Resultado<()> {
    en_servidor(estado, cliente, "cambiar_rol", |remoto, guardar, _| {
        servidor::cambiar_rol(remoto, guardar, email, rol)
    })
    .unwrap_or_else(|| Err(solo_con_servidor()))
}

/// Lo quita del proyecto (pierde el acceso de inmediato) o cancela su invitación.
// Red o `cm`: corre en un hilo aparte para no congelar la ventana (un comando síncrono de Tauri
// corre en el hilo principal).
#[tauri::command(async)]
pub fn eliminar_usuario(estado: State<'_, AppState>, email: String) -> Resultado<()> {
    eliminar_en(
        &estado,
        &ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema),
        &email,
    )
}

pub fn eliminar_en<L: Llavero>(
    estado: &AppState,
    cliente: &ClienteSupabase<L>,
    email: &str,
) -> Resultado<()> {
    en_servidor(estado, cliente, "eliminar_usuario", |remoto, guardar, _| {
        servidor::eliminar(remoto, guardar, email)
    })
    .unwrap_or_else(|| Err(solo_con_servidor()))
}

/// Cliente del servidor con la sesión de la cuenta de Unity VC activa.
fn cliente_con_sesion(estado: &AppState) -> Resultado<ClienteSupabase<LlaveroSistema>> {
    let email = crate::cm::lectura::whoami(estado)?;
    crate::supabase::login_unity::asegurar_sesion_servidor_del_equipo(estado, &email)?;
    Ok(ClienteSupabase::new(
        Entorno::actual().proyecto(),
        LlaveroSistema,
    ))
}

/// Pide entrar al proyecto de ese repositorio de Unity VC. Libre: quien pide todavía no tiene rol.
#[tauri::command(async)]
pub fn solicitar_acceso(
    estado: State<'_, AppState>,
    org: String,
    repo: String,
    mensaje: String,
) -> Resultado<()> {
    solicitudes::solicitar(&cliente_con_sesion(&estado)?, &org, &repo, &mensaje)
}

/// Retira la solicitud propia.
#[tauri::command(async)]
pub fn retirar_solicitud_acceso(
    estado: State<'_, AppState>,
    org: String,
    repo: String,
) -> Resultado<()> {
    solicitudes::retirar(&cliente_con_sesion(&estado)?, &org, &repo)
}

/// Solicitudes que esperan respuesta en el proyecto abierto. Sin servidor: ninguna.
#[tauri::command(async)]
pub fn listar_solicitudes_acceso(estado: State<'_, AppState>) -> Resultado<Vec<SolicitudAcceso>> {
    let cliente = ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema);
    en_servidor(
        &estado,
        &cliente,
        "listar_solicitudes_acceso",
        |remoto, _, _| solicitudes::listar(remoto.cliente, remoto.proyecto),
    )
    .unwrap_or_else(|| Ok(Vec::new()))
}

/// Deja entrar a la persona con `rol` y rehace la copia local del equipo.
#[tauri::command(async)]
pub fn aprobar_solicitud_acceso(
    estado: State<'_, AppState>,
    usuario_id: String,
    rol: Rol,
) -> Resultado<()> {
    let cliente = ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema);
    en_servidor(
        &estado,
        &cliente,
        "aprobar_solicitud_acceso",
        |remoto, guardar, _| {
            solicitudes::aprobar(remoto.cliente, remoto.proyecto, &usuario_id, rol)?;
            // Ya entró: si la copia local no se pudo rehacer ahora, se rehace al listar.
            let _ = servidor::refrescar(remoto, guardar);
            Ok(())
        },
    )
    .unwrap_or_else(|| Err(solo_con_servidor()))
}

#[tauri::command(async)]
pub fn rechazar_solicitud_acceso(estado: State<'_, AppState>, usuario_id: String) -> Resultado<()> {
    let cliente = ClienteSupabase::new(Entorno::actual().proyecto(), LlaveroSistema);
    en_servidor(
        &estado,
        &cliente,
        "rechazar_solicitud_acceso",
        |remoto, _, _| solicitudes::rechazar(remoto.cliente, remoto.proyecto, &usuario_id),
    )
    .unwrap_or_else(|| Err(solo_con_servidor()))
}
