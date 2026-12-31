//! Qué objetos cambiaron entre dos versiones de una escena o un prefab de Unity (YAML de texto).
//! Una escena suele pasar del límite del visor de líneas; esto dice lo que de verdad cambió.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

const MAX_OBJETOS: usize = 80;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CambiosEscena {
    pub agregados: Vec<String>,
    pub borrados: Vec<String>,
    /// Objeto → componentes que cambiaron.
    pub modificados: BTreeMap<String, Vec<String>>,
    /// Hubo más objetos de los que se listan.
    pub recortado: bool,
}

pub fn es_escena(ruta: &str) -> bool {
    let ruta = ruta.to_ascii_lowercase();
    ruta.ends_with(".unity") || ruta.ends_with(".prefab")
}

struct Bloque<'a> {
    tipo: &'a str,
    texto: &'a str,
}

/// `fileID` → bloque. Cada uno empieza por `--- !u!<clase> &<fileID>`.
fn bloques(texto: &str) -> HashMap<&str, Bloque<'_>> {
    let mut salida = HashMap::new();
    let mut inicio = if texto.starts_with("--- !u!") {
        Some(0)
    } else {
        texto.find("\n--- !u!").map(|p| p + 1)
    };
    while let Some(desde) = inicio {
        let siguiente = texto[desde..].find("\n--- !u!").map(|p| desde + p + 1);
        let bloque = &texto[desde..siguiente.unwrap_or(texto.len())];
        let mut lineas = bloque.lines();
        let id = lineas
            .next()
            .and_then(|l| l.split('&').nth(1))
            .and_then(|l| l.split_whitespace().next());
        if let Some(id) = id {
            let tipo = lineas.next().unwrap_or_default().trim_end_matches(':');
            salida.insert(
                id,
                Bloque {
                    tipo,
                    texto: bloque,
                },
            );
        }
        inicio = siguiente;
    }
    salida
}

fn campo<'a>(texto: &'a str, nombre: &str) -> Option<&'a str> {
    texto
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(nombre))
        .map(|v| v.trim().trim_matches(['"', '\'']))
        .filter(|v| !v.is_empty())
}

fn referencia<'a>(texto: &'a str, nombre: &str) -> Option<&'a str> {
    campo(texto, nombre)?
        .split("fileID:")
        .nth(1)?
        .split([',', '}'])
        .next()
        .map(str::trim)
}

/// Nombre del objeto al que pertenece un bloque; `None` si es un ajuste de la escena.
fn objeto(b: &Bloque<'_>, todos: &HashMap<&str, Bloque<'_>>) -> Option<String> {
    match b.tipo {
        "GameObject" => campo(b.texto, "m_Name:").map(String::from),
        "PrefabInstance" => {
            // El nombre va en `m_Modifications`: la línea `value:` que sigue a la de `m_Name`.
            let desde = b.texto.find("propertyPath: m_Name")?;
            campo(&b.texto[desde..], "value:").map(|n| format!("{n} (prefab)"))
        }
        _ => objeto(todos.get(referencia(b.texto, "m_GameObject:")?)?, todos)
            .filter(|_| b.tipo != "GameObject"),
    }
}

pub fn comparar(antes: &str, despues: &str) -> CambiosEscena {
    let limpiar = |t: &str| t.replace("\r\n", "\n");
    let (antes, despues) = (limpiar(antes), limpiar(despues));
    let (a, b) = (bloques(&antes), bloques(&despues));
    let es_raiz = |x: &Bloque<'_>| matches!(x.tipo, "GameObject" | "PrefabInstance");
    let nombre = |x: &Bloque<'_>, todos: &HashMap<&str, Bloque<'_>>| {
        objeto(x, todos).unwrap_or_else(|| {
            if es_raiz(x) {
                "(sin nombre)"
            } else {
                "(ajustes de la escena)"
            }
            .to_string()
        })
    };
    let solo_en = |x: &HashMap<&str, Bloque<'_>>, y: &HashMap<&str, Bloque<'_>>| {
        let mut nombres: Vec<String> = x
            .iter()
            .filter(|(id, v)| es_raiz(v) && !y.contains_key(*id))
            .map(|(_, v)| nombre(v, x))
            .collect();
        nombres.sort();
        nombres
    };
    let mut agregados = solo_en(&b, &a);
    let mut borrados = solo_en(&a, &b);

    let mut cambios: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // Un componente de un objeto nuevo o borrado ya se cuenta con su objeto.
    let duena_nueva = |v: &Bloque<'_>, otra: &HashMap<&str, Bloque<'_>>| {
        referencia(v.texto, "m_GameObject:").is_some_and(|g| !otra.contains_key(g))
    };
    for (id, v) in &b {
        let como = match a.get(id) {
            Some(viejo) if viejo.texto.trim_end() != v.texto.trim_end() => v.tipo.to_string(),
            None if !es_raiz(v) && !duena_nueva(v, &a) => format!("{} (nuevo)", v.tipo),
            _ => continue,
        };
        cambios.entry(nombre(v, &b)).or_default().insert(como);
    }
    for (id, v) in &a {
        if !b.contains_key(id) && !es_raiz(v) && !duena_nueva(v, &b) {
            cambios
                .entry(nombre(v, &a))
                .or_default()
                .insert(format!("{} (quitado)", v.tipo));
        }
    }
    let recortado = [agregados.len(), borrados.len(), cambios.len()]
        .iter()
        .any(|n| *n > MAX_OBJETOS);
    agregados.truncate(MAX_OBJETOS);
    borrados.truncate(MAX_OBJETOS);
    CambiosEscena {
        agregados,
        borrados,
        modificados: cambios
            .into_iter()
            .take(MAX_OBJETOS)
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect(),
        recortado,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!104 &2\nRenderSettings:\n  m_Fog: 0\n--- !u!1 &10\nGameObject:\n  m_Name: Puerta\n--- !u!4 &11\nTransform:\n  m_GameObject: {fileID: 10}\n  m_LocalPosition: {x: 0, y: 0, z: 0}\n--- !u!1 &20\nGameObject:\n  m_Name: Vieja\n--- !u!4 &21\nTransform:\n  m_GameObject: {fileID: 20}\n";

    #[test]
    fn dice_que_objetos_cambiaron_y_en_que_componente() {
        let nueva = BASE
            .replace("x: 0,", "x: 5,")
            .replace("m_Fog: 0", "m_Fog: 1")
            .replace(
                "--- !u!1 &20\nGameObject:\n  m_Name: Vieja\n--- !u!4 &21\nTransform:\n  m_GameObject: {fileID: 20}\n",
                "--- !u!1 &30\nGameObject:\n  m_Name: Caja Fuerte\n--- !u!114 &31\nMonoBehaviour:\n  m_GameObject: {fileID: 30}\n--- !u!65 &12\nBoxCollider:\n  m_GameObject: {fileID: 10}\n--- !u!1001 &40\nPrefabInstance:\n  m_Modification:\n    m_Modifications:\n    - target: {fileID: 1}\n      propertyPath: m_Name\n      value: Lampara\n",
            );
        // Los finales de línea de Windows no cuentan como cambio.
        let c = comparar(BASE, &nueva.replace('\n', "\r\n"));
        assert_eq!(c.agregados, ["Caja Fuerte", "Lampara (prefab)"]);
        assert_eq!(c.borrados, ["Vieja"]);
        assert_eq!(
            c.modificados["Puerta"],
            ["BoxCollider (nuevo)", "Transform"]
        );
        assert_eq!(c.modificados["(ajustes de la escena)"], ["RenderSettings"]);
        assert_eq!(c.modificados.len(), 2);
        assert_eq!(comparar(BASE, BASE), CambiosEscena::default());
        assert_eq!(comparar("", "no es yaml"), CambiosEscena::default());
    }

    #[test]
    fn solo_escenas_y_prefabs() {
        assert!(es_escena("/Assets/Nivel.Unity") && es_escena("/a.prefab"));
        assert!(!es_escena("/a.cs"));
    }
}
