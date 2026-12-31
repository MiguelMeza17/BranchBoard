//! Plantillas de MCP (`prompts`): encargos listos que la IA ofrece como comandos.

use serde_json::{json, Value};

use crate::error::{Error, Resultado};

struct Plantilla {
    nombre: &'static str,
    descripcion: &'static str,
    /// `(nombre, descripción)` del único dato que pide.
    dato: Option<(&'static str, &'static str)>,
    /// `{}` se cambia por el dato.
    texto: &'static str,
}

const PLANTILLAS: &[Plantilla] = &[
    Plantilla {
        nombre: "que_sigue",
        descripcion: "Cómo va el proyecto y qué conviene hacer ahora",
        dato: None,
        texto: "Usa que_sigue de BranchBoard y dime en pocas líneas qué está en curso, qué espera por mí y qué conviene hacer primero. No cambies nada.",
    },
    Plantilla {
        nombre: "revisar_tarea",
        descripcion: "Revisa los cambios de una tarea contra lo que pide",
        dato: Some(("id", "Id de la tarea, ej. T-101")),
        texto: "Revisa la tarea {} de BranchBoard: ver_tarea, cambios_de_rama y cambios_de_archivo con los scripts y escenas que importan. Compara con lo que pide y dime si la autorizarías, qué falta y qué puede fallar. No cambies nada: autorizar o rechazar lo hago yo en la app.",
    },
    Plantilla {
        nombre: "trabajar_tarea",
        descripcion: "Toma una tarea y trabájala hasta mandarla a revisión",
        dato: Some(("id", "Id de la tarea, ej. T-101")),
        texto: "Trabaja la tarea {} de BranchBoard. Lee ver_tarea y mira cambios_sin_enviar: si hay cambios que no son tuyos, para y pregúntame. Tómala con tomar_tarea (o ir_a_tarea si ya es mía), haz lo que pide, revisa errores_de_unity, envía solo tus archivos con enviar_cambios y, cuando esté completa, enviar_a_revision. Al final deja en comentar_tarea qué hiciste, qué probaste y qué falta.",
    },
    Plantilla {
        nombre: "planificar_sprint",
        descripcion: "Propone un sprint a partir de un objetivo",
        dato: Some(("objetivo", "Qué se quiere lograr")),
        texto: "Planifica un sprint en BranchBoard para: {}. Mira listar_tareas y ver_avance, elige las tareas que ya existen y di cuáles faltan, con una duración realista según el ritmo. Muéstrame la propuesta y espera mi visto bueno antes de crear o asignar nada.",
    },
];

pub fn lista() -> Vec<Value> {
    PLANTILLAS
        .iter()
        .map(|p| {
            let datos: Vec<_> = p
                .dato
                .iter()
                .map(|(n, d)| json!({ "name": n, "description": d, "required": true }))
                .collect();
            json!({ "name": p.nombre, "description": p.descripcion, "arguments": datos })
        })
        .collect()
}

pub fn obtener(nombre: &str, datos: &Value) -> Resultado<Value> {
    let p = PLANTILLAS
        .iter()
        .find(|p| p.nombre == nombre)
        .ok_or_else(|| Error::NoEncontrado("la plantilla".into()))?;
    let valor = match p.dato {
        None => "",
        Some((n, _)) => datos[n]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| Error::Validacion(format!("Falta el dato {n}")))?,
    };
    Ok(json!({
        "description": p.descripcion,
        "messages": [{ "role": "user", "content": { "type": "text", "text": p.texto.replace("{}", valor) } }],
    }))
}
