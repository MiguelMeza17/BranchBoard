//! Solicitudes de acceso a un proyecto (migración `20261222230000_solicitudes_acceso.sql`).
//!
//! Quien tiene acceso al repositorio en Unity VC pero no está en el equipo de BranchBoard pide entrar;
//! Líderes y Administradores aprueban (eligiendo el rol) o rechazan. El servidor revisa todo: la app solo
//! traduce.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::cliente::ClienteSupabase;
use super::miembros::exigir_uuid;
use crate::error::{Error, Resultado};
use crate::modelo::Rol;
use crate::servidor::pat::Llavero;

/// Qué le pasa a quien pregunta con un repositorio de Unity VC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoAcceso {
    /// Ese repositorio todavía no tiene proyecto en BranchBoard.
    SinProyecto,
    /// Ya está en el equipo.
    Miembro,
    /// Pidió entrar y espera respuesta.
    Pendiente,
    /// El proyecto existe, no está en el equipo y no ha pedido entrar.
    SinSolicitud,
}

/// Una solicitud, como la ven Líderes y Administradores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolicitudAcceso {
    pub usuario_id: String,
    pub correo: String,
    #[serde(default)]
    pub nombre: String,
    #[serde(default)]
    pub apellido: String,
    #[serde(default)]
    pub mensaje: String,
    pub solicitado_en: String,
}

pub fn ruta_solicitudes(proyecto: &str) -> String {
    format!(
        "/rest/v1/solicitudes_acceso?select=usuario_id,correo,nombre,apellido,mensaje,solicitado_en&proyecto_id=eq.{proyecto}&order=solicitado_en"
    )
}

fn repo(org: &str, repo: &str) -> Value {
    json!({ "p_org": org, "p_repo": repo })
}

pub fn estado<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    org: &str,
    repositorio: &str,
) -> Resultado<EstadoAcceso> {
    let r = cliente.llamar(
        "POST",
        "/rest/v1/rpc/estado_acceso_unity",
        Some(&repo(org, repositorio)),
    )?;
    serde_json::from_value(r)
        .map_err(|_| Error::Servidor("respuesta que la app no entiende".into()))
}

pub fn solicitar<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    org: &str,
    repositorio: &str,
    mensaje: &str,
) -> Resultado<()> {
    let mut cuerpo = repo(org, repositorio);
    cuerpo["p_mensaje"] = json!(mensaje.trim());
    cliente.llamar("POST", "/rest/v1/rpc/solicitar_acceso", Some(&cuerpo))?;
    Ok(())
}

pub fn retirar<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    org: &str,
    repositorio: &str,
) -> Resultado<()> {
    cliente.llamar(
        "POST",
        "/rest/v1/rpc/retirar_solicitud_acceso",
        Some(&repo(org, repositorio)),
    )?;
    Ok(())
}

pub fn listar<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    proyecto: &str,
) -> Resultado<Vec<SolicitudAcceso>> {
    let r = cliente.llamar("GET", &ruta_solicitudes(exigir_uuid(proyecto)?), None)?;
    serde_json::from_value(r)
        .map_err(|_| Error::Servidor("respuesta que la app no entiende".into()))
}

pub fn aprobar<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    proyecto: &str,
    usuario_id: &str,
    rol: Rol,
) -> Resultado<()> {
    cliente.llamar(
        "POST",
        "/rest/v1/rpc/aprobar_solicitud_acceso",
        Some(&json!({ "p_proyecto": exigir_uuid(proyecto)?, "p_usuario": exigir_uuid(usuario_id)?, "p_rol": rol })),
    )?;
    Ok(())
}

pub fn rechazar<L: Llavero>(
    cliente: &ClienteSupabase<L>,
    proyecto: &str,
    usuario_id: &str,
) -> Resultado<()> {
    cliente.llamar(
        "POST",
        "/rest/v1/rpc/rechazar_solicitud_acceso",
        Some(
            &json!({ "p_proyecto": exigir_uuid(proyecto)?, "p_usuario": exigir_uuid(usuario_id)? }),
        ),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_estado_se_lee_como_lo_devuelve_el_servidor() {
        for (texto, esperado) in [
            ("sin_proyecto", EstadoAcceso::SinProyecto),
            ("miembro", EstadoAcceso::Miembro),
            ("pendiente", EstadoAcceso::Pendiente),
            ("sin_solicitud", EstadoAcceso::SinSolicitud),
        ] {
            assert_eq!(
                serde_json::from_value::<EstadoAcceso>(json!(texto)).unwrap(),
                esperado
            );
        }
    }

    #[test]
    fn la_ruta_filtra_por_proyecto() {
        assert!(ruta_solicitudes("p1").contains("proyecto_id=eq.p1"));
    }
}
