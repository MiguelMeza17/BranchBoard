//! Servidor MCP con un proyecto temporal en memoria, para conectarle una IA de verdad (#315).
//! Solo lee ramas de BranchBoard-Pruebas; lo que la IA cree se pierde al cerrarlo.
//! `BB315_CLAVE`: clave de prueba. Escucha en 47316 (no choca con la app) y se cierra solo a los 5 minutos.
use std::sync::Arc;

use branchboard_lib::{
    cm::lectura,
    db::{
        tareas as db_tareas,
        usuarios::{self, Usuario},
        Db,
    },
    estado::AppState,
    identidad::acceso::RepoUnityVc,
    mcp::{http::Servidor, protocolo},
    modelo::Rol,
};

fn main() {
    let clave = std::env::var("BB315_CLAVE").expect("falta BB315_CLAVE");
    let estado = AppState::default();
    let correo = lectura::whoami(&estado).expect("sesión de cm");
    let db = Db::en_memoria().unwrap();
    usuarios::insertar(
        db.conexion(),
        &Usuario {
            email: correo.clone(),
            nombre: "Persona".into(),
            apellido: "Prueba".into(),
            rol: Rol::Administrador,
            fecha_alta: "2026-12-23".into(),
        },
    )
    .unwrap();
    estado.abrir_proyecto(db);
    estado.fijar_usuario(Some(&correo));
    estado.fijar_workspace(
        None,
        Some(RepoUnityVc {
            repo: "BranchBoard-Pruebas/BranchBoard-Pruebas".into(),
            org: "MiguelM17".into(),
        }),
    );
    let creada = protocolo::responder(
        &estado,
        r#"{"id":1,"method":"tools/call","params":{"name":"crear_tarea","arguments":{"titulo":"Rama con cambios","tipo":"Scripting"}}}"#,
    );
    assert!(creada.cambio, "{:?}", creada.texto);
    estado
        .con_db(|db| {
            let mut t = db_tareas::listar(db.conexion())?.remove(0);
            t.rama_asociada = Some(std::env::var("BB315_RAMA").unwrap_or("/main/dev/T-101".into()));
            db_tareas::actualizar(db.conexion(), &t)
        })
        .unwrap();
    let estado = Arc::new(estado);
    let _servidor = Servidor::iniciar(
        47316,
        clave,
        Arc::new(move |m| protocolo::responder(&estado, m).texto),
    )
    .unwrap();
    println!("listo");
    std::thread::sleep(std::time::Duration::from_secs(300));
}
