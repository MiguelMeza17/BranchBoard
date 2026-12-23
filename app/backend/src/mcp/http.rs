//! Transporte HTTP de MCP: un solo `POST /mcp`, solo en este equipo y con clave.

use std::io::Read;
use std::sync::{Arc, RwLock};

use tiny_http::{Header, Method, Request, Response, Server};

use super::Responder;
use crate::error::{Error, Resultado};

/// Un mensaje de MCP es texto corto; lo más largo son los detalles de una tarea.
const MAX_CUERPO: u64 = 1024 * 1024;

pub struct Servidor {
    http: Arc<Server>,
    clave: Arc<RwLock<String>>,
    hilo: Option<std::thread::JoinHandle<()>>,
}

impl Servidor {
    /// Escucha en `127.0.0.1:puerto` (`0` = cualquiera libre) hasta que se suelta.
    pub fn iniciar(puerto: u16, clave: String, responder: Responder) -> Resultado<Self> {
        let http = Arc::new(escuchar(puerto)?);
        let clave = Arc::new(RwLock::new(clave));
        let (escucha, clave_hilo) = (http.clone(), clave.clone());
        let puerto = http.server_addr().to_ip().map_or(puerto, |d| d.port());
        let hilo = std::thread::spawn(move || {
            for pedido in escucha.incoming_requests() {
                let (clave, responder) = (clave_hilo.clone(), responder.clone());
                std::thread::spawn(move || atender(pedido, puerto, &clave, &responder));
            }
        });
        Ok(Self {
            http,
            clave,
            hilo: Some(hilo),
        })
    }

    pub fn cambiar_clave(&self, clave: String) {
        *self.clave.write().unwrap_or_else(|e| e.into_inner()) = clave;
    }

    #[cfg(test)]
    pub fn puerto(&self) -> u16 {
        self.http.server_addr().to_ip().unwrap().port()
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        self.http.unblock();
        if let Some(hilo) = self.hilo.take() {
            let _ = hilo.join();
        }
    }
}

/// Al apagarlo, `tiny_http` suelta el puerto un instante después: se reintenta hasta medio segundo para
/// que apagar y encender seguido no diga que está ocupado.
fn escuchar(puerto: u16) -> Resultado<Server> {
    for _ in 0..10 {
        if let Ok(servidor) = Server::http(("127.0.0.1", puerto)) {
            return Ok(servidor);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(Error::Validacion(format!(
        "No se pudo encender: el puerto {puerto} está ocupado. ¿Hay otra ventana de BranchBoard abierta?"
    )))
}

fn cabecera<'a>(pedido: &'a Request, nombre: &'static str) -> Option<&'a str> {
    pedido
        .headers()
        .iter()
        .find(|h| h.field.equiv(nombre))
        .map(|h| h.value.as_str())
}

/// Compara sin cortar en la primera diferencia.
fn iguales(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// `Some(código)` si el pedido no se atiende.
fn rechazo(pedido: &Request, puerto: u16, clave: &str) -> Option<u16> {
    // Una página web abierta en el navegador no puede hablarle: siempre manda `Origin`, y si apunta su
    // propio dominio a 127.0.0.1 se delata en `Host`.
    let host = cabecera(pedido, "Host").unwrap_or_default();
    if cabecera(pedido, "Origin").is_some()
        || (host != format!("127.0.0.1:{puerto}") && host != format!("localhost:{puerto}"))
    {
        return Some(403);
    }
    let dada = cabecera(pedido, "Authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if clave.is_empty() || !iguales(dada.trim(), clave) {
        return Some(401);
    }
    if pedido.url() != "/mcp" {
        return Some(404);
    }
    if *pedido.method() != Method::Post {
        return Some(405);
    }
    None
}

fn atender(mut pedido: Request, puerto: u16, clave: &RwLock<String>, responder: &Responder) {
    let clave = clave.read().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(codigo) = rechazo(&pedido, puerto, &clave) {
        let _ = pedido.respond(Response::empty(codigo));
        return;
    }
    let mut cuerpo = String::new();
    let leido = pedido
        .as_reader()
        .take(MAX_CUERPO + 1)
        .read_to_string(&mut cuerpo);
    if leido.is_err() || cuerpo.len() as u64 > MAX_CUERPO {
        let _ = pedido.respond(Response::empty(if leido.is_err() { 400 } else { 413 }));
        return;
    }
    let _ = match responder(&cuerpo) {
        Some(texto) => {
            let tipo = Header::from_bytes("Content-Type", "application/json; charset=utf-8")
                .expect("cabecera fija");
            pedido.respond(Response::from_string(texto).with_header(tipo))
        }
        None => pedido.respond(Response::empty(202)),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servidor() -> Servidor {
        let eco: Responder = Arc::new(|t| (t != "aviso").then(|| format!("eco {t}")));
        Servidor::iniciar(0, "clave-buena".into(), eco).unwrap()
    }

    fn codigo(r: Result<ureq::Response, ureq::Error>) -> u16 {
        match r {
            Ok(r) => r.status(),
            Err(ureq::Error::Status(c, _)) => c,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn exige_la_clave_y_rechaza_paginas_web() {
        let s = servidor();
        let url = format!("http://127.0.0.1:{}/mcp", s.puerto());
        let con = |clave: &str| ureq::post(&url).set("Authorization", &format!("Bearer {clave}"));

        assert_eq!(codigo(ureq::post(&url).send_string("x")), 401);
        assert_eq!(codigo(con("clave-mala!").send_string("x")), 401);
        assert_eq!(
            codigo(
                con("clave-buena")
                    .set("Origin", "https://malo.com")
                    .send_string("x")
            ),
            403
        );
        assert_eq!(
            codigo(con("clave-buena").set("Host", "malo.com").send_string("x")),
            403
        );
        let ok = con("clave-buena").send_string("hola").unwrap();
        assert_eq!(ok.into_string().unwrap(), "eco hola");
        assert_eq!(codigo(con("clave-buena").send_string("aviso")), 202);
        let get = ureq::get(&url).set("Authorization", "Bearer clave-buena");
        assert_eq!(codigo(get.call()), 405);
        let largo = "a".repeat(MAX_CUERPO as usize + 1);
        assert_eq!(codigo(con("clave-buena").send_string(&largo)), 413);

        s.cambiar_clave("otra".into());
        assert_eq!(codigo(con("clave-buena").send_string("x")), 401);
        assert_eq!(codigo(con("otra").send_string("x")), 200);
    }

    #[test]
    fn al_apagarlo_libera_el_puerto() {
        let s = servidor();
        let puerto = s.puerto();
        let eco: Responder = Arc::new(|_| None);
        assert!(Servidor::iniciar(puerto, "x".into(), eco.clone()).is_err());
        drop(s);
        assert!(Servidor::iniciar(puerto, "x".into(), eco).is_ok());
    }
}
