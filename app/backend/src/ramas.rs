//! Ramas de tareas y sus protecciones (issue #83). Ver "Protección de ramas" en BACKEND.md.
//!
//! - Nombre: `<id>-<título en minúsculas con guiones>`, ej. `T-101-combate-jugador`.
//!   En Unity VC la `/` separa niveles, así que el `task/<id>-<nombre>` del diseño
//!   original no se puede crear (probado 2026-11-14: `BR_NOT_FOUND`).
//! - Tarea general: hija de `/main/dev`, desde su cabeza **actual**. Subtarea:
//!   hija de la rama de su tarea padre, también desde su cabeza actual.
//! - Máximo 8 niveles: `main → dev → tarea` y hasta cinco subtareas, una dentro de otra.
//!   En Unity VC la ruta completa ya es la cadena de ancestros, así que los
//!   niveles se cuentan con los segmentos de la ruta, sin pedir nada al servidor.
//! - Nunca check-in a `/main` ni a `/main/dev`, para ningún rol.
//! - Crear la rama va por la API REST (no necesita workspace); cambiar de rama
//!   (`cm switch`) va por `cm`, en el workspace de quien trabaja.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::cm::lectura::{rama_actual_workspace, EstadoWorkspace};
use crate::cm::Comando;
use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::servidor::{ClienteServidor, Rama};

pub const RAMA_MAIN: &str = "/main";
pub const RAMA_DEV: &str = "/main/dev";
/// Cadena máxima: `main → dev → tarea` y hasta cinco subtareas, una dentro de otra.
pub const MAX_NIVELES: usize = 8;
/// Largo máximo de la parte del título en el nombre de la rama.
const MAX_LARGO_TITULO: usize = 30;

/// Niveles de una ruta de rama: `/main` = 1, `/main/dev` = 2, …
pub fn niveles(ruta: &str) -> usize {
    ruta.split('/').filter(|s| !s.is_empty()).count()
}

/// `T-101` + `Sistema de combate` → `T-101-sistema-de-combate`.
pub fn nombre_rama(id: &str, titulo: &str) -> Resultado<String> {
    let id = id.trim();
    if !id_valido(id) {
        return Err(Error::Validacion(format!(
            "El identificador de la tarea no es válido: {id}"
        )));
    }
    let parte = titulo_para_rama(titulo);
    Ok(if parte.is_empty() {
        id.to_string()
    } else {
        format!("{id}-{parte}")
    })
}

/// `T-101`, `T-101-1`, `T-101-1-2`…
fn id_valido(id: &str) -> bool {
    let mut partes = id.split('-');
    partes.next() == Some("T") && {
        let numeros: Vec<&str> = partes.collect();
        !numeros.is_empty()
            && numeros
                .iter()
                .all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    }
}

/// Minúsculas, sin tildes, solo `a-z0-9` y guiones, sin cortar una palabra a la mitad.
fn titulo_para_rama(titulo: &str) -> String {
    let mut texto = String::new();
    for c in titulo.chars().flat_map(char::to_lowercase) {
        let c = sin_tilde(c);
        if c.is_ascii_alphanumeric() {
            texto.push(c);
        } else if !texto.is_empty() && !texto.ends_with('-') {
            texto.push('-');
        }
    }
    let texto = texto.trim_end_matches('-');
    if texto.len() <= MAX_LARGO_TITULO {
        return texto.to_string();
    }
    let corto = &texto[..MAX_LARGO_TITULO];
    match corto.rfind('-') {
        Some(i) if i > 0 => corto[..i].to_string(),
        _ => corto.to_string(),
    }
}

fn sin_tilde(c: char) -> char {
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        otro => otro,
    }
}

/// Ruta completa de la rama nueva. Tarea general (`rama_padre = None`): hija de
/// `/main/dev`. Subtarea: hija de la rama de su padre, que tiene que ser una rama
/// de tarea. Se rechaza si pasaría de [`MAX_NIVELES`], antes de tocar el servidor.
pub fn ruta_rama_nueva(rama_padre: Option<&str>, nombre: &str) -> Resultado<String> {
    let padre = match rama_padre {
        None => RAMA_DEV.to_string(),
        Some(p) => {
            let p = p.trim().trim_end_matches('/');
            if !p.starts_with(&format!("{RAMA_DEV}/")) {
                return Err(Error::Validacion(format!(
                    "La rama de la tarea padre ({p}) no es una rama de tarea"
                )));
            }
            p.to_string()
        }
    };
    let ruta = format!("{padre}/{nombre}");
    if niveles(&ruta) > MAX_NIVELES {
        return Err(Error::Validacion(format!(
            "No se puede crear la rama: pasaría de {MAX_NIVELES} niveles, contando main y dev"
        )));
    }
    Ok(ruta)
}

/// Nunca check-in a `main` ni a `dev`, para ningún rol, ni el Administrador.
/// Todo lo que corra `cm checkin` llama a esto antes.
pub fn validar_destino_checkin(rama: &str) -> Resultado<()> {
    let rama = rama.trim().trim_end_matches('/');
    if rama.eq_ignore_ascii_case(RAMA_MAIN) || rama.eq_ignore_ascii_case(RAMA_DEV) {
        return Err(Error::Validacion(format!(
            "No se pueden enviar cambios directo a {rama}: los cambios entran a dev solo al unir una tarea revisada"
        )));
    }
    Ok(())
}

/// Crea la rama de la tarea `id` en el servidor, desde la cabeza **actual** de su
/// padre (`/main/dev` o la rama de la tarea padre). Devuelve la rama creada; su
/// `name` es lo que se guarda en `rama_asociada`.
pub fn crear_rama_tarea(
    cliente: &ClienteServidor,
    repo: &str,
    rama_padre: Option<&str>,
    id: &str,
    titulo: &str,
) -> Resultado<Rama> {
    let ruta = ruta_rama_nueva(rama_padre, &nombre_rama(id, titulo)?)?;
    let ruta_padre = rama_padre.map_or(RAMA_DEV, |p| p.trim().trim_end_matches('/'));
    let padre = cliente
        .rama(repo, ruta_padre)?
        .ok_or_else(|| Error::NoEncontrado(format!("la rama {ruta_padre} en Unity VC")))?;
    if cliente.rama(repo, &ruta)?.is_some() {
        return Err(Error::Validacion(format!("La rama {ruta} ya existe")));
    }
    let comentario = format!("Rama de {}: {}", id.trim(), titulo.trim());
    cliente.crear_rama(repo, &ruta, padre.head_changeset, &comentario)
}

/// Una tarea de la cadena que va desde la tarea general hasta la que se toma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TareaDeCadena {
    pub id: String,
    pub titulo: String,
    /// `rama_asociada` actual; `None` si todavía no tiene rama.
    pub rama: Option<String>,
}

/// Una rama que hay que crear: para qué tarea, su ruta y la de su padre.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RamaPorCrear {
    id: String,
    titulo: String,
    ruta: String,
    ruta_padre: String,
}

/// Al tomar o asignar una subtarea, **sus ancestros sin rama reciben la suya**
/// (decidido 2026-11-14): la rama de una subtarea vive dentro de la de su padre,
/// así que si el padre todavía no tiene, se crea primero, desde la cabeza actual
/// de dev o de su propio padre.
///
/// `cadena` va de la tarea general a la tarea que se toma (inclusive). Crea, de
/// arriba abajo, las ramas que falten y devuelve `(id, rama)` de cada una creada
/// para que quien llama guarde `rama_asociada`. Si una ya existe en el servidor
/// con la ruta esperada (ej. un intento anterior que se cortó a la mitad), se
/// reusa en vez de fallar. El límite de niveles se revisa para toda la cadena
/// antes de crear nada.
pub fn crear_ramas_de_cadena(
    cliente: &ClienteServidor,
    repo: &str,
    cadena: &[TareaDeCadena],
) -> Resultado<Vec<(String, Rama)>> {
    let mut creadas = Vec::new();
    for paso in planear_cadena(cadena)? {
        let rama = match cliente.rama(repo, &paso.ruta)? {
            Some(existente) => existente,
            None => {
                let padre = cliente.rama(repo, &paso.ruta_padre)?.ok_or_else(|| {
                    Error::NoEncontrado(format!("la rama {} en Unity VC", paso.ruta_padre))
                })?;
                let comentario = format!("Rama de {}: {}", paso.id, paso.titulo.trim());
                cliente.crear_rama(repo, &paso.ruta, padre.head_changeset, &comentario)?
            }
        };
        creadas.push((paso.id, rama));
    }
    Ok(creadas)
}

/// Qué ramas faltan en la cadena y con qué ruta, sin tocar el servidor.
fn planear_cadena(cadena: &[TareaDeCadena]) -> Resultado<Vec<RamaPorCrear>> {
    if cadena.is_empty() {
        return Err(Error::Validacion("No hay tarea para crear su rama".into()));
    }
    let mut padre: Option<String> = None;
    let mut faltan = Vec::new();
    for tarea in cadena {
        let ruta = match &tarea.rama {
            Some(r) => r.trim().trim_end_matches('/').to_string(),
            None => {
                let ruta =
                    ruta_rama_nueva(padre.as_deref(), &nombre_rama(&tarea.id, &tarea.titulo)?)?;
                faltan.push(RamaPorCrear {
                    id: tarea.id.trim().to_string(),
                    titulo: tarea.titulo.clone(),
                    ruta: ruta.clone(),
                    ruta_padre: padre.clone().unwrap_or_else(|| RAMA_DEV.to_string()),
                });
                ruta
            }
        };
        padre = Some(ruta);
    }
    Ok(faltan)
}

/// `cm switch` del workspace de `carpeta` a `rama`, y comprueba que quedó ahí.
/// Con cambios sin check-in **no** se cambia: `cm switch` se queda esperando una
/// respuesta que la app no puede dar (probado 2026-11-14), así que se revisa antes
/// y se avisa. Los archivos privados (nunca agregados) no cuentan: no lo bloquean.
pub fn cambiar_a_rama(estado: &AppState, carpeta: &Path, rama: &str) -> Resultado<EstadoWorkspace> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(RAMA_MAIN) {
        return Err(Error::Validacion(format!("Rama no válida: {rama}")));
    }
    let pendientes = cambios_pendientes(estado, carpeta)?;
    if !pendientes.is_empty() {
        return Err(Error::CambiosSinEnviar(pendientes.len()));
    }
    Comando::cm()
        .arg("switch")
        .arg(format!("br:{rama}"))
        .en(carpeta)
        .exigir_exito(estado)?;
    let ahora = rama_actual_workspace(estado, carpeta)?;
    if ahora.rama != rama {
        return Err(Error::Cm(format!(
            "Tu carpeta quedó en {} en vez de {rama}",
            ahora.rama
        )));
    }
    Ok(ahora)
}

/// Cambia el workspace local de `carpeta` a un changeset puntual `cs:<n>` (#112).
/// Bloquea si hay cambios sin check-in para evitar perder trabajo o colgar `cm switch`.
pub fn cambiar_a_changeset(
    estado: &AppState,
    carpeta: &Path,
    changeset: i64,
) -> Resultado<EstadoWorkspace> {
    if changeset <= 0 {
        return Err(Error::Validacion(
            "El número de envío debe ser positivo".into(),
        ));
    }
    let pendientes = cambios_pendientes(estado, carpeta)?;
    if !pendientes.is_empty() {
        return Err(Error::CambiosSinEnviar(pendientes.len()));
    }
    Comando::cm()
        .args(["switch", &format!("cs:{changeset}")])
        .en(carpeta)
        .exigir_exito(estado)?;
    let ahora = rama_actual_workspace(estado, carpeta)?;
    if ahora.changeset != Some(changeset) {
        return Err(Error::Cm(format!(
            "Tu carpeta quedó en el envío {:?} en vez del {changeset}",
            ahora.changeset
        )));
    }
    Ok(ahora)
}

/// Comprueba que los cambios sin enviar se puedan pasar a `rama` tal como está en el servidor: ninguno
/// de esos archivos puede ser distinto entre el punto de la carpeta y la cabeza de `rama`. No toca nada.
pub fn comprobar_que_se_pueden_llevar(
    estado: &AppState,
    carpeta: &Path,
    rama: &str,
) -> Resultado<()> {
    let pendientes = cambios_pendientes_detallados(estado, carpeta)?;
    if pendientes.is_empty() {
        return Ok(());
    }
    let actual = rama_actual_workspace(estado, carpeta)?
        .changeset
        .ok_or_else(|| Error::Cm("no se supo en qué envío está tu carpeta".into()))?;
    let cabeza = cabeza_de_rama(estado, carpeta, rama)?;
    if actual == cabeza {
        return Ok(());
    }
    let diff = diff_de_envios(estado, carpeta, actual, cabeza)?;
    let rutas: Vec<String> = pendientes
        .into_iter()
        .flat_map(|p| std::iter::once(p.ruta).chain(p.ruta_anterior))
        .collect();
    let choques = rutas_que_chocan(&rutas, &diff);
    if choques.is_empty() {
        return Ok(());
    }
    Err(Error::Validacion(format!(
        "No se pueden pasar tus cambios: en {rama} estos archivos son distintos: {}. Tus cambios siguen donde estaban",
        resumir(&choques)
    )))
}

/// Las primeras rutas y cuántas más hay, para un mensaje.
pub(crate) fn resumir(rutas: &[String]) -> String {
    let muestra = rutas[..rutas.len().min(5)].join(", ");
    match rutas.len().saturating_sub(5) {
        0 => muestra,
        n => format!("{muestra} y {n} más"),
    }
}

pub(crate) fn diff_de_envios(
    estado: &AppState,
    carpeta: &Path,
    desde: i64,
    hasta: i64,
) -> Resultado<String> {
    Comando::cm()
        .args(["diff", &format!("cs:{desde}"), &format!("cs:{hasta}")])
        .arg("--format={status}|{path}|{srccmpath}")
        .en(carpeta)
        .exigir_exito(estado)
}

/// Changeset de la cabeza de `rama`. `cm find branch` filtra por el último nombre, no por la ruta.
fn cabeza_de_rama(estado: &AppState, carpeta: &Path, rama: &str) -> Resultado<i64> {
    let rama = rama.trim().trim_end_matches('/');
    let nombre = rama.rsplit('/').next().unwrap_or(rama);
    let salida = Comando::cm()
        .args(["find", "branch"])
        .arg(format!("where name='{nombre}'"))
        .args(["--format={changeset}|{name}", "--nototal"])
        .en(carpeta)
        .exigir_exito(estado)?;
    interpretar_cabeza(&salida, rama)
        .ok_or_else(|| Error::NoEncontrado(format!("la rama {rama} en Unity VC")))
}

fn interpretar_cabeza(salida: &str, rama: &str) -> Option<i64> {
    salida.lines().find_map(|l| {
        let (cs, nombre) = l.trim().split_once('|')?;
        nombre
            .eq_ignore_ascii_case(rama)
            .then(|| cs.parse().ok())
            .flatten()
    })
}

/// Rutas de un `cm diff --format={status}|{path}|{srccmpath}`; las borradas también cuentan.
fn rutas_de_diff(diff: &str, con_origen: bool) -> Vec<String> {
    diff.lines()
        .flat_map(|l| {
            l.split('|')
                .skip(1)
                .take(if con_origen { 2 } else { 1 })
                .map(normalizar_ruta_repo)
                .collect::<Vec<_>>()
        })
        .filter(|r| !r.is_empty())
        .collect()
}

/// De `pendientes`, las que el diff también toca: la misma ruta o una carpeta que la contiene.
pub(crate) fn rutas_que_chocan(pendientes: &[String], diff: &str) -> Vec<String> {
    let otras: Vec<String> = rutas_de_diff(diff, true)
        .iter()
        .map(|r| normalizar_ruta_status(r))
        .collect();
    let dentro = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.starts_with('/'));
    pendientes
        .iter()
        .filter(|p| {
            let p = normalizar_ruta_status(p);
            otras
                .iter()
                .any(|o| *o == p || dentro(&p, o) || dentro(o, &p))
        })
        .cloned()
        .collect()
}

/// Número del shelve que `cm switch --noinput` dice haber creado (`sh:21@repo…`).
pub(crate) fn shelve_creado(salida: &str) -> Option<i64> {
    salida.match_indices("sh:").find_map(|(i, _)| {
        let resto = &salida[i + 3..];
        let fin = resto.find(|c: char| !c.is_ascii_digit())?;
        (resto[fin..].starts_with('@'))
            .then(|| resto[..fin].parse().ok())
            .flatten()
    })
}

/// Cambia la carpeta a `rama` **llevándose** los cambios sin enviar (#106, corregido 2026-12-24).
///
/// `cm switch --noinput` los guarda en un shelve. Según el equipo, `cm` los vuelve a poner solo y borra el
/// shelve (visto en 2026-11) o **los deja ahí sin avisar**, aunque las dos ramas estén en el mismo punto
/// (visto en 2026-12). En el segundo caso se aplica aquí y se comprueba que estén todos; si algo falla, se
/// vuelve a donde estaba con los cambios puestos. El shelve se borra solo cuando están todos.
pub fn cambiar_a_rama_llevando_cambios(
    estado: &AppState,
    carpeta: &Path,
    rama: &str,
) -> Resultado<EstadoWorkspace> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return Err(Error::Validacion(format!(
            "Rama de tarea no válida: {rama}"
        )));
    }
    let antes = rama_actual_workspace(estado, carpeta)?;
    if antes.rama.eq_ignore_ascii_case(rama) {
        return Ok(antes);
    }
    let pendientes = cambios_pendientes(estado, carpeta)?;
    if pendientes.is_empty() {
        return cambiar_a_rama(estado, carpeta, rama);
    }
    comprobar_que_se_pueden_llevar(estado, carpeta, rama)?;

    let salida = Comando::cm()
        .args(["switch", &format!("br:{rama}"), "--noinput"])
        .en(carpeta)
        .exigir_exito(estado)?;
    let shelve = shelve_creado(&salida);
    let guardado = |e: Error| {
        match shelve {
        Some(sh) => Error::Cm(format!(
            "no se pudieron pasar tus cambios a {rama}. Búscalos en Unity VC, en el shelve {sh}. {e}"
        )),
        None => e,
    }
    };
    let ahora = rama_actual_workspace(estado, carpeta).map_err(guardado)?;
    if !ahora.rama.eq_ignore_ascii_case(rama) {
        return Err(guardado(Error::Cm(format!(
            "Tu carpeta quedó en {} en vez de {rama}",
            ahora.rama
        ))));
    }
    // Sin shelve no había nada que guardar (ej. archivos con otra fecha y el mismo contenido).
    let Some(sh) = shelve else {
        return Ok(ahora);
    };
    let puestos = cambios_pendientes(estado, carpeta).map_err(guardado)?;
    let contenido: Vec<String> = contenido_de_shelve(estado, carpeta, sh)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, r)| r)
        .collect();
    if !puestos.is_empty() || contenido.is_empty() {
        // `cm` ya los puso: solo falta agregar los nuevos, que deja como privados.
        reagregar_privados(estado, carpeta, &pendientes).map_err(guardado)?;
        exigir_puestos(estado, carpeta, &pendientes).map_err(guardado)?;
        return Ok(ahora);
    }
    let Err(error) = aplicar_shelve(estado, carpeta, sh, &contenido) else {
        // Ya están todos en la carpeta. Si el shelve se quedara, no dejaría borrar la rama de la que salió.
        let _ = borrar_shelve(estado, carpeta, sh);
        return Ok(ahora);
    };

    // El shelve existe y los tiene todos: se quita lo que alcanzó a ponerse y se vuelve al punto de partida.
    let vuelta = (|| {
        Comando::cm()
            .args(["undo", ".", "-r"])
            .en(carpeta)
            .exigir_exito(estado)?;
        Comando::cm()
            .args(["switch", &format!("br:{}", antes.rama), "--noinput"])
            .en(carpeta)
            .exigir_exito(estado)?;
        aplicar_shelve(estado, carpeta, sh, &contenido)
    })();
    Err(match vuelta {
        Ok(()) => Error::Cm(format!(
            "no se pudieron pasar tus cambios a {rama}; siguen en {}. {error}",
            antes.rama
        )),
        Err(_) => guardado(error),
    })
}

/// `(tipo, ruta)` de lo guardado en el shelve `sh` (`A`, `C`, `D`, `M`); error si ya no existe.
pub(crate) fn contenido_de_shelve(
    estado: &AppState,
    carpeta: &Path,
    sh: i64,
) -> Resultado<Vec<(String, String)>> {
    let diff = Comando::cm()
        .args(["diff", &format!("sh:{sh}")])
        .arg("--format={status}|{path}|{srccmpath}")
        .en(carpeta)
        .exigir_exito(estado)?;
    Ok(diff
        .lines()
        .filter_map(|l| {
            let mut p = l.trim().split('|');
            let (tipo, ruta) = (p.next()?.to_string(), normalizar_ruta_repo(p.next()?));
            (!ruta.is_empty()).then_some((tipo, ruta))
        })
        .collect())
}

/// Pone en la carpeta los cambios del shelve `sh` y comprueba que estén todos.
pub(crate) fn aplicar_shelve(
    estado: &AppState,
    carpeta: &Path,
    sh: i64,
    contenido: &[String],
) -> Resultado<()> {
    Comando::cm()
        .args(["shelveset", "apply", &format!("sh:{sh}")])
        .en(carpeta)
        .exigir_exito(estado)?;
    exigir_puestos(estado, carpeta, contenido)
}

pub(crate) fn borrar_shelve(estado: &AppState, carpeta: &Path, sh: i64) -> Resultado<()> {
    Comando::cm()
        .args(["shelveset", "delete", &format!("sh:{sh}")])
        .en(carpeta)
        .exigir_exito(estado)?;
    Ok(())
}

/// Comprueba que todas las `rutas` salgan como cambios sin enviar.
fn exigir_puestos(estado: &AppState, carpeta: &Path, rutas: &[String]) -> Resultado<()> {
    let puestos: std::collections::HashSet<String> = cambios_pendientes(estado, carpeta)?
        .iter()
        .map(|p| normalizar_ruta_status(p))
        .collect();
    let faltan: Vec<&str> = rutas
        .iter()
        .filter(|r| !puestos.contains(&normalizar_ruta_status(r)))
        .map(String::as_str)
        .collect();
    if faltan.is_empty() {
        return Ok(());
    }
    Err(Error::Cm(format!("faltaron: {}", faltan.join(", "))))
}

/// `cm add` de los archivos de `pendientes` que quedaron como privados.
fn reagregar_privados(estado: &AppState, carpeta: &Path, pendientes: &[String]) -> Resultado<()> {
    let antes: std::collections::HashSet<String> = pendientes
        .iter()
        .map(|p| normalizar_ruta_status(p))
        .collect();
    let privados = Comando::cm()
        .args(["status", "--private", "--short"])
        .en(carpeta)
        .exigir_exito(estado)?;
    let mut faltan: Vec<String> = interpretar_pendientes_en(carpeta, &privados)
        .into_iter()
        .filter(|p| antes.contains(&normalizar_ruta_status(p)))
        .collect();
    if faltan.is_empty() {
        return Ok(());
    }
    // Padres primero si se movió un directorio agregado junto con sus hijos.
    faltan.sort_by_key(|p| p.len());
    Comando::cm()
        .arg("add")
        .args(&faltan)
        .en(carpeta)
        .exigir_exito(estado)?;
    Ok(())
}

pub(crate) fn normalizar_ruta_status(ruta: &str) -> String {
    ruta.trim().replace('\\', "/").to_lowercase()
}

/// Borra (cierra) una rama de tarea huérfana en Unity VC (`cm branch delete`).
/// Nunca permite borrar `/main` ni `/main/dev`.
pub fn borrar_rama(estado: &AppState, repo_cm: &str, rama: &str) -> Resultado<()> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return Err(Error::Validacion(format!(
            "Solo se pueden borrar ramas de tarea, no {rama}"
        )));
    }
    Comando::cm()
        .args(["branch", "delete"])
        .arg(format!("br:{rama}@{repo_cm}"))
        .exigir_exito(estado)?;
    Ok(())
}

/// Marca en Unity VC una rama como eliminada usando el atributo
/// `branchboard_eliminada` (#103). Como Unity VC no tiene "cerrar rama",
/// esto deja constancia del motivo sin fallar si el servidor no permite crear
/// atributos o la rama aún no fue subida.
pub fn marcar_rama_eliminada(
    estado: &AppState,
    repo_cm: &str,
    rama: &str,
    justificacion: &str,
) -> Resultado<()> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return Err(Error::Validacion(format!(
            "Solo se pueden marcar ramas de tarea, no {rama}"
        )));
    }
    let atributo = format!("att:branchboard_eliminada@{repo_cm}");
    let _ = Comando::cm()
        .args(["attribute", "create"])
        .arg(&atributo)
        .exigir_exito(estado);
    let _ = Comando::cm()
        .args(["attribute", "set"])
        .arg(&atributo)
        .arg(format!("br:{rama}@{repo_cm}"))
        .arg(justificacion.trim())
        .exigir_exito(estado);
    Ok(())
}

/// Purga una rama y sus changesets huérfanos en Unity VC (`cm branch delete --delete-changesets`, #103).
/// Si el workspace está sobre esa rama, primero intenta moverlo a `/main/dev`.
/// Devuelve `true` si la rama se purgó; `false` si Unity VC la conservó en el
/// historial (p. ej. porque ya fue mergeada, prestada o tiene hijas terminadas).
pub fn purgar_rama_definitiva(
    estado: &AppState,
    workspace: Option<&Path>,
    repo_cm: &str,
    rama: &str,
) -> Resultado<bool> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return Err(Error::Validacion(format!(
            "Solo se pueden purgar ramas de tarea, no {rama}"
        )));
    }
    if let Some(carpeta) = workspace {
        if let Ok(actual) = rama_actual_workspace(estado, carpeta) {
            if actual.rama.eq_ignore_ascii_case(rama) {
                let _ = cambiar_a_rama(estado, carpeta, RAMA_DEV);
            }
        }
    }
    let ok = Comando::cm()
        .args(["branch", "delete"])
        .arg(format!("br:{rama}@{repo_cm}"))
        .arg("--delete-changesets")
        .exigir_exito(estado)
        .is_ok();
    Ok(ok)
}

/// Descarta todos los cambios pendientes sin check-in del workspace (`cm undo -r .`).
pub fn descartar_cambios_pendientes(estado: &AppState, carpeta: &Path) -> Resultado<()> {
    let pendientes = cambios_pendientes(estado, carpeta)?;
    if pendientes.is_empty() {
        return Ok(());
    }
    Comando::cm()
        .args(["undo", "-r", "."])
        .en(carpeta)
        .exigir_exito(estado)?;
    Ok(())
}

/// Revierte `rama` en Unity VC hasta su changeset inicial (justo antes de borrar progreso, #100).
/// - Si ningún changeset de la rama fue origen de un merge/préstamo: cambia el workspace fuera si
///   estaba en ella y ejecuta `cm changeset delete` de la cabeza hacia atrás.
/// - Si algún changeset fue prestado/mergeado: hace `cm merge cs:<cabeza> --subtractive --interval-origin=cs:<base> --merge`
///   y `cm checkin --all` sobre `rama`.
///
/// Devuelve el changeset base resultante si se revirtieron changesets.
pub fn revertir_rama_a_base(
    estado: &AppState,
    workspace: &Path,
    repo_cm: &str,
    rama: &str,
    motivo: &str,
) -> Resultado<Option<i64>> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return Err(Error::Validacion(format!(
            "Solo se puede revertir una rama de tarea, no {rama}"
        )));
    }

    let pares = changesets_de_rama_cm(estado, repo_cm, rama)?;
    if pares.is_empty() {
        return Ok(None);
    }
    let cs_base = pares[0].1;
    let cabeza = pares.last().unwrap().0;

    let merges = Comando::cm()
        .args(["find", "merge"])
        .arg(format!(
            "where srcbranch='br:{rama}' on repository '{repo_cm}'"
        ))
        .args(["--format={srcchangeset}", "--nototal"])
        .exigir_exito(estado)?;
    let hay_merges = merges.lines().any(|l| !l.trim().is_empty());

    if hay_merges {
        descartar_cambios_pendientes(estado, workspace)?;
        cambiar_a_rama(estado, workspace, rama)?;
        Comando::cm()
            .args([
                "merge",
                &format!("cs:{cabeza}"),
                "--subtractive",
                &format!("--interval-origin=cs:{cs_base}"),
                "--merge",
            ])
            .en(workspace)
            .exigir_exito(estado)?;
        Comando::cm()
            .args(["checkin", "--all", &format!("-c={motivo}")])
            .en(workspace)
            .exigir_exito(estado)?;
        let nuevo_estado = crate::cm::lectura::rama_actual_workspace(estado, workspace)?;
        Ok(nuevo_estado.changeset)
    } else {
        descartar_cambios_pendientes(estado, workspace)?;
        let actual = crate::cm::lectura::rama_actual_workspace(estado, workspace)?;
        if actual.rama == rama {
            cambiar_a_rama(estado, workspace, RAMA_DEV)?;
        }
        for (cs, _) in pares.into_iter().rev() {
            Comando::cm()
                .args(["changeset", "delete", &format!("cs:{cs}@{repo_cm}")])
                .exigir_exito(estado)?;
        }
        Ok(Some(cs_base))
    }
}

/// Archivos con cambios sin check-in en el workspace (agregados, modificados,
/// copiados/reemplazados por shelve, borrados, movidos o desprotegidos), sin contar los privados.
pub fn cambios_pendientes(estado: &AppState, carpeta: &Path) -> Resultado<Vec<String>> {
    Ok(cambios_pendientes_detallados(estado, carpeta)?
        .into_iter()
        .map(|a| a.ruta)
        .collect())
}

pub fn cambios_pendientes_detallados(
    estado: &AppState,
    carpeta: &Path,
) -> Resultado<Vec<crate::actividad_pendiente::ArchivoPendiente>> {
    let texto = Comando::cm()
        .args([
            "status",
            "--controlledchanged",
            "--changed",
            "--localdeleted",
            "--localmoved",
            "--xml",
            "--wkrootrelativepaths",
        ])
        .en(carpeta)
        .exigir_exito(estado)?;
    interpretar_pendientes_xml(&texto)
}

pub(crate) fn interpretar_pendientes_xml(
    texto: &str,
) -> Resultado<Vec<crate::actividad_pendiente::ArchivoPendiente>> {
    let documento = roxmltree::Document::parse(texto)
        .map_err(|_| Error::Cm("Unity VC devolvió una lista de cambios no válida".into()))?;
    let raiz = documento.root_element();
    if !raiz.has_tag_name("StatusOutput") {
        return Err(Error::Cm("Unity VC devolvió un estado no válido".into()));
    }
    let cambios = match raiz.children().find(|n| n.has_tag_name("Changes")) {
        Some(cambios) => cambios,
        None => {
            // Tras un check-in, cm omite Changes por completo cuando el
            // workspace está limpio. La cabecera válida distingue este caso
            // de una respuesta incompleta o de otro formato.
            let changeset = raiz
                .children()
                .find(|n| n.has_tag_name("WorkspaceStatus"))
                .and_then(|n| n.children().find(|n| n.has_tag_name("Status")))
                .and_then(|n| n.children().find(|n| n.has_tag_name("Changeset")))
                .and_then(|n| n.text())
                .and_then(|t| t.parse::<i64>().ok());
            return if changeset.is_some() {
                Ok(Vec::new())
            } else {
                Err(Error::Cm(
                    "Unity VC no devolvió un estado completo de la carpeta".into(),
                ))
            };
        }
    };
    let mut archivos = Vec::new();
    for cambio in cambios.children().filter(|n| n.has_tag_name("Change")) {
        let campo = |nombre: &str| {
            cambio
                .children()
                .find(|n| n.has_tag_name(nombre))
                .and_then(|n| n.text())
                .unwrap_or_default()
        };
        let ruta = crate::actividad_pendiente::normalizar_ruta(campo("Path"))?;
        let estado = campo("Type").to_string();
        if ruta.is_empty() || estado.is_empty() {
            return Err(Error::Cm("Cambio de Unity VC sin ruta o estado".into()));
        }
        let anterior = campo("OldPath");
        archivos.push(crate::actividad_pendiente::ArchivoPendiente {
            ruta,
            estado,
            ruta_anterior: if anterior.is_empty() {
                None
            } else {
                Some(crate::actividad_pendiente::normalizar_ruta(anterior)?)
            },
        });
    }
    Ok(archivos)
}

fn normalizar_raiz_comparacion(ruta: &Path) -> String {
    let raw = ruta.to_string_lossy().replace('\\', "/");
    raw.strip_prefix("//?/")
        .unwrap_or(&raw)
        .trim_end_matches('/')
        .to_string()
}

fn quitar_prefijo_base(linea_norm: &str, base: &str) -> Option<String> {
    if !base.is_empty()
        && linea_norm.len() > base.len()
        && linea_norm.as_bytes()[base.len()] == b'/'
        && linea_norm[..base.len()].eq_ignore_ascii_case(base)
    {
        return Some(linea_norm[base.len() + 1..].to_string());
    }
    None
}

fn hacer_relativa_al_workspace(carpeta: &Path, ruta: &str) -> String {
    let raw = ruta.trim().replace('\\', "/");
    let limpia = raw.strip_prefix("//?/").unwrap_or(&raw);
    let base_a = normalizar_raiz_comparacion(carpeta);
    if let Some(rel) = quitar_prefijo_base(limpia, &base_a) {
        return rel;
    }
    if let Ok(canon) = std::fs::canonicalize(carpeta) {
        let base_b = normalizar_raiz_comparacion(&canon);
        if let Some(rel) = quitar_prefijo_base(limpia, &base_b) {
            return rel;
        }
    }
    limpia.trim_start_matches('/').to_string()
}

fn interpretar_pendientes_en(carpeta: &Path, texto: &str) -> Vec<String> {
    interpretar_pendientes(texto)
        .into_iter()
        .map(|l| hacer_relativa_al_workspace(carpeta, &l))
        .filter(|l| !l.is_empty())
        .collect()
}

fn interpretar_pendientes(texto: &str) -> Vec<String> {
    texto
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Comprueba que el workspace esté en `rama_esperada` (guardia de rama), verifica
/// que existan cambios pendientes y ejecuta `cm checkin --all` (#105).
/// Devuelve el número de changeset resultante.
pub fn hacer_checkin_workspace(
    estado: &AppState,
    carpeta: &Path,
    rama_esperada: &str,
    comentario: &str,
) -> Resultado<i64> {
    let rama_esperada = rama_esperada.trim().trim_end_matches('/');
    validar_destino_checkin(rama_esperada)?;
    let actual = rama_actual_workspace(estado, carpeta)?;
    if !actual.rama.eq_ignore_ascii_case(rama_esperada) {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto está en la rama {}, pero esta tarea es de la rama {rama_esperada} — cambia de rama antes de continuar",
            actual.rama
        )));
    }
    let pendientes = cambios_pendientes(estado, carpeta)?;
    if pendientes.is_empty() {
        return Err(Error::Validacion(
            "No hay cambios pendientes para enviar".into(),
        ));
    }
    Comando::cm()
        .args(["checkin", "--all", &format!("-c={comentario}")])
        .en(carpeta)
        .exigir_exito(estado)?;
    let despues = rama_actual_workspace(estado, carpeta)?;
    Ok(despues.changeset.or(actual.changeset).unwrap_or(0))
}

/// Resultado de traer cambios prestados a una rama en Unity VC (#108).
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoMergePrestamo {
    pub changeset: i64,
    pub archivos: Vec<String>,
}

/// Lista `(changeset_id, parent)` de `rama` ordenados de menor a mayor en Unity VC.
pub fn changesets_de_rama_cm(
    estado: &AppState,
    repo_cm: &str,
    rama: &str,
) -> Resultado<Vec<(i64, i64)>> {
    let rama = rama.trim().trim_end_matches('/');
    let texto_cs = Comando::cm()
        .args(["find", "changeset"])
        .arg(format!("where branch='{rama}' on repository '{repo_cm}'"))
        .args(["--format={changesetid} {parent}", "--nototal"])
        .exigir_exito(estado)?;

    let mut pares: Vec<(i64, i64)> = Vec::new();
    for linea in texto_cs.lines() {
        let mut partes = linea.split_whitespace();
        if let (Some(a), Some(b)) = (partes.next(), partes.next()) {
            if let (Ok(cs), Ok(parent)) = (a.parse::<i64>(), b.parse::<i64>()) {
                pares.push((cs, parent));
            }
        }
    }
    pares.sort_by_key(|(cs, _)| *cs);
    Ok(pares)
}

fn exigir_workspace_limpio_en_rama(
    estado: &AppState,
    workspace: &Path,
    rama_esperada: &str,
    accion: &str,
) -> Resultado<i64> {
    let rama_esperada = rama_esperada.trim().trim_end_matches('/');
    let actual = rama_actual_workspace(estado, workspace)?;
    if !actual.rama.eq_ignore_ascii_case(rama_esperada) {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto está en la rama {}, pero esta tarea es de la rama {rama_esperada} — cambia de rama antes de continuar",
            actual.rama
        )));
    }
    let pendientes = cambios_pendientes(estado, workspace)?;
    if !pendientes.is_empty() {
        return Err(Error::Validacion(format!(
            "Tienes {} cambio(s) sin enviar en esta rama. Envíalos antes de {accion}",
            pendientes.len()
        )));
    }
    Comando::cm()
        .args(["update", "."])
        .en(workspace)
        .exigir_exito(estado)?;
    let actualizado = rama_actual_workspace(estado, workspace)?;
    Ok(actualizado.changeset.or(actual.changeset).unwrap_or(0))
}

fn normalizar_ruta_repo(ruta: &str) -> String {
    ruta.trim()
        .trim_matches('"')
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

pub(crate) fn validar_ruta_relativa_workspace(
    workspace: &Path,
    ruta: &str,
) -> Resultado<std::path::PathBuf> {
    let norm = normalizar_ruta_repo(ruta);
    if norm.is_empty() {
        return Err(Error::Validacion("Ruta de archivo vacía".into()));
    }
    let rel = std::path::Path::new(&norm);
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(_) => {}
            _ => {
                return Err(Error::Validacion(format!(
                    "Ruta de archivo no permitida: {ruta}"
                )));
            }
        }
    }
    Ok(workspace.join(rel))
}

fn parsear_archivos_diff(salida: &str) -> Vec<String> {
    let mut archivos = std::collections::BTreeSet::new();
    for linea in salida.lines() {
        let limpia = linea.trim();
        if limpia.is_empty() {
            continue;
        }
        let partes: Vec<&str> = limpia.split('|').collect();
        match partes.as_slice() {
            [tipo, ..] if tipo.trim().eq_ignore_ascii_case("D") => continue,
            [_, ruta] => {
                let norm = normalizar_ruta_repo(ruta);
                if !norm.is_empty() {
                    archivos.insert(norm);
                }
            }
            [_, ruta, origen] => {
                for r in [*ruta, *origen] {
                    let norm = normalizar_ruta_repo(r);
                    if !norm.is_empty() {
                        archivos.insert(norm);
                    }
                }
            }
            _ => {
                let norm = normalizar_ruta_repo(limpia);
                if !norm.is_empty() {
                    archivos.insert(norm);
                }
            }
        }
    }
    archivos.into_iter().collect()
}

fn tiene_conflicto_merge_preview(salida: &str) -> bool {
    salida.lines().any(|linea| {
        let l = linea.trim();
        l.starts_with("FILE_CONFLICT")
            || l.contains("_CONFLICT")
            || l.to_lowercase().contains("conflicto")
    })
}

/// Trae cambios de `rama_origen` (`Some(cs)` puntual o `None` todos) al workspace
/// situado en `rama_destino` usando `cm merge --cherrypicking --merge` + `cm checkin --all` (#108).
pub fn traer_cambios_workspace(
    estado: &AppState,
    workspace: &Path,
    repo_cm: &str,
    rama_destino: &str,
    rama_origen: &str,
    hash: Option<i64>,
    comentario: &str,
) -> Resultado<ResultadoMergePrestamo> {
    validar_destino_checkin(rama_destino)?;
    let pares = changesets_de_rama_cm(estado, repo_cm, rama_origen)?;
    if pares.is_empty() {
        return Err(Error::Validacion(
            "La tarea origen todavía no tiene envíos para traer".into(),
        ));
    }

    let (cs_obj, cs_interval_origin) = match hash {
        Some(cs) => {
            if !pares.iter().any(|(id, _)| *id == cs) {
                return Err(Error::NoEncontrado(format!(
                    "el envío {cs} en la rama {rama_origen}"
                )));
            }
            (cs, None)
        }
        None => {
            let base = pares[0].1;
            let cabeza = pares.last().unwrap().0;
            (cabeza, (pares.len() > 1).then_some(base))
        }
    };

    let cs_antes = exigir_workspace_limpio_en_rama(
        estado,
        workspace,
        rama_destino,
        "traer cambios de otra rama",
    )?;

    let mut args = vec![
        "merge".to_string(),
        format!("cs:{cs_obj}"),
        "--cherrypicking".to_string(),
    ];
    if let Some(base) = cs_interval_origin {
        args.push(format!("--interval-origin=cs:{base}"));
    }
    args.push("--merge".to_string());
    args.push("--nointeractiveresolution".to_string());

    if let Err(e) = Comando::cm().args(&args).en(workspace).exigir_exito(estado) {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
        return Err(e);
    }
    if cambios_pendientes(estado, workspace)?.is_empty() {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
        return Err(Error::Validacion(
            "Los cambios elegidos ya estaban presentes o no producen diferencias en esta rama"
                .into(),
        ));
    }
    if let Err(e) = Comando::cm()
        .args(["checkin", "--all", &format!("-c={comentario}")])
        .en(workspace)
        .exigir_exito(estado)
    {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
        return Err(e);
    }

    let cs_merge = rama_actual_workspace(estado, workspace)?
        .changeset
        .ok_or_else(|| Error::Interno("No se pudo leer el envío de la unión".into()))?;
    let diff = Comando::cm()
        .args([
            "diff",
            &format!("cs:{cs_antes}@{repo_cm}"),
            &format!("cs:{cs_merge}@{repo_cm}"),
            "--repositorypaths",
            "--format={type}|{path}",
        ])
        .en(workspace)
        .exigir_exito(estado)?;

    Ok(ResultadoMergePrestamo {
        changeset: cs_merge,
        archivos: parsear_archivos_diff(&diff),
    })
}

/// Devuelve en Unity VC un préstamo mediante merge sustractivo de `changeset_merge` (#108).
/// Ejecuta primero la vista previa sin `--merge` para rechazar conflictos sin colgar `cm`.
pub fn devolver_cambios_workspace(
    estado: &AppState,
    workspace: &Path,
    rama_destino: &str,
    changeset_merge: i64,
    comentario: &str,
) -> Resultado<i64> {
    validar_destino_checkin(rama_destino)?;
    let actual_cs = exigir_workspace_limpio_en_rama(
        estado,
        workspace,
        rama_destino,
        "devolver cambios prestados",
    )?;

    let preview = Comando::cm()
        .args([
            "merge",
            &format!("cs:{changeset_merge}"),
            "--subtractive",
            "--machinereadable",
        ])
        .en(workspace)
        .ejecutar(estado)?;
    if tiene_conflicto_merge_preview(&preview.stdout)
        || tiene_conflicto_merge_preview(&preview.stderr)
    {
        return Err(Error::Validacion(
            "Hay conflictos al devolver estos cambios prestados; resuélvelos en Unity VC antes de continuar"
                .into(),
        ));
    }
    if !preview.exito() {
        let detalle = if !preview.stderr.trim().is_empty() {
            preview.stderr.trim().to_string()
        } else {
            preview.stdout.trim().to_string()
        };
        return Err(Error::Cm(detalle));
    }

    if let Err(e) = Comando::cm()
        .args([
            "merge",
            &format!("cs:{changeset_merge}"),
            "--subtractive",
            "--merge",
            "--nointeractiveresolution",
        ])
        .en(workspace)
        .exigir_exito(estado)
    {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
        return Err(e);
    }

    if !cambios_pendientes(estado, workspace)?.is_empty() {
        if let Err(e) = Comando::cm()
            .args(["checkin", "--all", &format!("-c={comentario}")])
            .en(workspace)
            .exigir_exito(estado)
        {
            let _ = Comando::cm()
                .args(["undo", "-r", "."])
                .en(workspace)
                .ejecutar(estado);
            return Err(e);
        }
    } else {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
    }

    Ok(rama_actual_workspace(estado, workspace)?
        .changeset
        .unwrap_or(actual_cs))
}

/// Archivos tocados por `changeset` (contra su changeset padre) en Unity VC (#109).
pub fn archivos_changeset(
    estado: &AppState,
    workspace: Option<&Path>,
    repo_cm: &str,
    changeset: i64,
) -> Resultado<Vec<String>> {
    let mut cmd = Comando::cm();
    cmd = cmd.args([
        "diff",
        &format!("cs:{changeset}@{repo_cm}"),
        "--repositorypaths",
        "--format={type}|{path}|{srccmpath}",
    ]);
    if let Some(ws) = workspace {
        cmd = cmd.en(ws);
    }
    let clave = (repo_cm.to_string(), changeset);
    if let Some(ya) = cache_archivos_changeset()
        .lock()
        .ok()
        .and_then(|c| c.get(&clave).cloned())
    {
        return Ok(ya);
    }
    let salida = cmd.exigir_exito(estado)?;
    let archivos = parsear_archivos_diff(&salida);
    if let Ok(mut cache) = cache_archivos_changeset().lock() {
        if cache.len() >= MAX_CACHE_ARCHIVOS_CHANGESET {
            cache.clear();
        }
        cache.insert(clave, archivos.clone());
    }
    Ok(archivos)
}

/// Lo que tocó un changeset no cambia nunca (los números no se reusan en el repositorio), así que
/// se guarda en memoria: el polling de cada 15 s lo pedía otra vez por cada préstamo vigente y
/// cada `cm diff` es un subproceso.
type CacheArchivosChangeset = HashMap<(String, i64), Vec<String>>;
const MAX_CACHE_ARCHIVOS_CHANGESET: usize = 4096;

fn cache_archivos_changeset() -> &'static Mutex<CacheArchivosChangeset> {
    static CACHE: OnceLock<Mutex<CacheArchivosChangeset>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Restaura `archivos_tocados` de la rama `rama_destino` a su revisión exacta en `cs_merge`
/// y crea un check-in automático si modificó archivos respecto a la cabeza actual (#109).
/// Devuelve el changeset resultante (`Some(cs)`) tras la limpieza.
pub fn eliminar_cambios_ajenos_workspace(
    estado: &AppState,
    workspace: &Path,
    repo_cm: &str,
    rama_destino: &str,
    cs_merge: i64,
    archivos_tocados: &[String],
    comentario: &str,
) -> Resultado<Option<i64>> {
    validar_destino_checkin(rama_destino)?;
    let rama_destino = rama_destino.trim().trim_end_matches('/');
    let actual = rama_actual_workspace(estado, workspace)?;
    if !actual.rama.eq_ignore_ascii_case(rama_destino) {
        return Err(Error::Validacion(format!(
            "Tu carpeta del proyecto está en la rama {}, pero esta tarea es de la rama {rama_destino} — cambia de rama antes de continuar",
            actual.rama
        )));
    }
    if archivos_tocados.is_empty() {
        return Err(Error::Validacion(
            "No hay cambios ajenos tocados que eliminar".into(),
        ));
    }

    let pendientes_antes: std::collections::HashSet<String> =
        cambios_pendientes(estado, workspace)?
            .into_iter()
            .map(|p| normalizar_ruta_status(&p))
            .collect();

    struct ArchivoTemporal(std::path::PathBuf);
    impl Drop for ArchivoTemporal {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    let marca = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut objetivos_checkin: Vec<String> = Vec::new();
    for (idx, ruta) in archivos_tocados.iter().enumerate() {
        let local = validar_ruta_relativa_workspace(workspace, ruta)?;
        let norm = normalizar_ruta_repo(ruta);
        let clave_status = norm.to_lowercase();

        if pendientes_antes.contains(&clave_status) {
            let _ = Comando::cm()
                .args(["undo", &norm])
                .en(workspace)
                .ejecutar(estado);
        }

        let tmp = ArchivoTemporal(std::env::temp_dir().join(format!(
            "branchboard-getfile-{}-{marca}-{idx}",
            std::process::id()
        )));
        let descarga = Comando::cm()
            .args([
                "getfile",
                &format!("serverpath:/{norm}#cs:{cs_merge}@{repo_cm}"),
                &format!("--file={}", tmp.0.to_string_lossy()),
            ])
            .en(workspace)
            .ejecutar(estado)?;

        if descarga.exito() {
            let bytes_origen = std::fs::read(&tmp.0)
                .map_err(|e| Error::Interno(format!("no se pudo leer {norm} restaurado: {e}")))?;
            let iguales = local.is_file()
                && std::fs::read(&local)
                    .map(|b| b == bytes_origen)
                    .unwrap_or(false);
            if !iguales {
                if let Some(padre) = local.parent() {
                    std::fs::create_dir_all(padre).map_err(|e| {
                        Error::Interno(format!("no se pudo crear carpeta para {norm}: {e}"))
                    })?;
                }
                let estaba = local.exists();
                std::fs::write(&local, &bytes_origen).map_err(|e| {
                    Error::Interno(format!("no se pudo escribir {norm} restaurado: {e}"))
                })?;
                if !estaba {
                    Comando::cm()
                        .args(["add", &norm])
                        .en(workspace)
                        .exigir_exito(estado)?;
                }
                objetivos_checkin.push(norm);
            }
        } else if local.exists() {
            let rm = Comando::cm()
                .args(["remove", &norm])
                .en(workspace)
                .ejecutar(estado)?;
            if rm.exito() {
                objetivos_checkin.push(norm);
            } else {
                let _ = std::fs::remove_file(&local);
            }
        }
    }

    if !objetivos_checkin.is_empty() {
        let pendientes_ahora: std::collections::HashSet<String> =
            cambios_pendientes(estado, workspace)?
                .into_iter()
                .map(|p| normalizar_ruta_status(&p))
                .collect();
        let mut filtrados: Vec<String> = objetivos_checkin
            .into_iter()
            .filter(|r| pendientes_ahora.contains(&r.to_lowercase()))
            .collect();
        filtrados.dedup();
        if !filtrados.is_empty() {
            let mut cmd = Comando::cm().arg("checkin");
            cmd = cmd.args(&filtrados);
            cmd = cmd
                .args(["--all", &format!("-c={comentario}")])
                .en(workspace);
            cmd.exigir_exito(estado)?;
        }
    }

    Ok(rama_actual_workspace(estado, workspace)?
        .changeset
        .or(actual.changeset))
}

/// Todos los merges del repositorio en **una** llamada a `cm` (`{srcbranch}|{type}|{srcchangeset}|{dstbranch}`).
/// El polling pedía un `cm find merge` por cada tarea activa (~1,5–2 s cada uno, verificado contra
/// BranchBoard-Pruebas): con varias tareas la vuelta duraba más que el intervalo de 15 s. Se lee una
/// vez y cada tarea busca lo suyo con [`ultimo_merge_en`].
pub fn merges_del_repo(estado: &AppState, repo_cm: &str) -> Resultado<String> {
    Comando::cm()
        .args(["find", "merge"])
        .arg(format!("on repository '{repo_cm}'"))
        .args([
            "--format={srcbranch}|{type}|{srcchangeset}|{dstbranch}",
            "--nototal",
        ])
        .exigir_exito(estado)
}

/// Último changeset de `rama` que se unió con un merge real (`merge`, nunca préstamos
/// `cherrypick`) hacia `rama_padre` en Unity VC (`cm find merge`, #104). `None` si nunca se unió.
/// La rama está cerrada solo si ese changeset es su último check-in (#283): si después siguió
/// recibiendo trabajo, no.
///
/// Trabaja sobre la salida de [`merges_del_repo`].
pub fn ultimo_merge_en(merges: &str, rama: &str, rama_padre: &str) -> Option<i64> {
    let rama = rama.trim().trim_end_matches('/');
    if !rama.starts_with(&format!("{RAMA_DEV}/")) {
        return None;
    }
    let de_la_rama: String = merges
        .lines()
        .filter_map(|linea| {
            let (src, resto) = linea.split_once('|')?;
            let src = src.trim().trim_start_matches("br:").trim_end_matches('/');
            src.eq_ignore_ascii_case(rama).then(|| format!("{resto}\n"))
        })
        .collect();
    parsear_ultimo_merge(&de_la_rama, rama_padre)
}

fn parsear_ultimo_merge(salida: &str, rama_padre: &str) -> Option<i64> {
    let rama_padre = rama_padre.trim().trim_end_matches('/');
    salida
        .lines()
        .filter_map(|linea| {
            let mut partes = linea.splitn(3, '|');
            let tipo = partes.next()?.trim();
            let cs = partes.next()?.trim().parse::<i64>().ok()?;
            let dst = partes
                .next()?
                .trim()
                .trim_start_matches("br:")
                .trim_end_matches('/');
            (tipo.eq_ignore_ascii_case("merge") && dst.eq_ignore_ascii_case(rama_padre))
                .then_some(cs)
        })
        .max()
}

/// Cerrada = se unió a su padre, después no tuvo check-ins y no tiene cambios sin check-in en el
/// workspace de esta PC.
///
/// `cabeza` es el changeset en el que está parada la rama: su último check-in o, si está vacía, aquel
/// del que nació; `None` solo si la rama ya no está. Unity VC conserva los merges de las ramas quitadas:
/// una rama nueva y vacía con el nombre de otra ya unida nace **después** de ese merge, así que su cabeza
/// es mayor y no está cerrada (`Etapa1` en VirusTF: merge del cs 86, nacida del 127).
///
/// **Única regla**: la usan el cierre por detección (#104) y las ramas importadas (#283). Con dos copias
/// distintas, una reabría la tarea y la otra la cerraba en cada vuelta.
pub fn cerrada_sin_trabajo_despues(
    ultimo_merge: Option<i64>,
    cabeza: Option<i64>,
    con_pendientes: bool,
) -> bool {
    match ultimo_merge {
        Some(unido) => !con_pendientes && cabeza.map_or(true, |c| c <= unido),
        None => false,
    }
}

/// Changesets de `rama` que son destino de un merge (de cualquier tipo: merge de
/// una tarea, cherrypick o sustractivo), con `cm find merge … dstbranch` (#225).
/// Probado 2026-11-17 en BranchBoard-Pruebas: en `/main/dev` devuelve los cs de los
/// merges de las tareas y no el del check-in directo.
pub fn destinos_de_merge(
    estado: &AppState,
    repo_cm: &str,
    rama: &str,
) -> Resultado<std::collections::BTreeSet<i64>> {
    let rama = rama.trim().trim_end_matches('/');
    let salida = Comando::cm()
        .args(["find", "merge"])
        .arg(format!(
            "where dstbranch='br:{rama}' on repository '{repo_cm}'"
        ))
        .args(["--format={dstchangeset}", "--nototal"])
        .exigir_exito(estado)?;
    Ok(interpretar_destinos_merge(&salida))
}

fn interpretar_destinos_merge(salida: &str) -> std::collections::BTreeSet<i64> {
    salida
        .lines()
        .filter_map(|l| l.trim().parse::<i64>().ok())
        .collect()
}

/// Mueve los check-ins directos `changesets` de `rama_origen` (`/main` o
/// `/main/dev`) a `rama_tarea` y los quita de `rama_origen` (#225). Devuelve los
/// changesets de la reversión, del más nuevo al más viejo.
///
/// `rama_tarea` tiene que nacer **antes** del primer check-in directo (en `dev`,
/// del padre del primero; en `main`, de la cabeza de `dev`): si nace después de
/// revertirlos, `cm merge --cherrypicking` responde "No se han detectados merges"
/// (probado 2026-11-17). Pasos, cada uno con su vista previa para no colgar `cm`:
/// 1. En `rama_tarea`, `cm merge cs:<n> --cherrypicking --merge` + check-in por
///    cada uno, del más viejo al más nuevo. Se salta si `ya_en_la_rama` (un
///    traslado anterior se cortó después de este paso).
/// 2. En `rama_origen`, `cm merge cs:<n> --subtractive --merge` + check-in por cada
///    uno, del más nuevo al más viejo. **Única excepción** a
///    [`validar_destino_checkin`]: solo para esta reversión, y el comando que la
///    llama exige Líder o Administrador.
/// 3. Vuelve el workspace a la rama en la que estaba.
#[allow(clippy::too_many_arguments)]
pub fn trasladar_cambios_workspace(
    estado: &AppState,
    workspace: &Path,
    rama_origen: &str,
    rama_tarea: &str,
    changesets: &[i64],
    ya_en_la_rama: bool,
    comentario_traslado: &str,
    comentario_reversion: &str,
) -> Resultado<Vec<i64>> {
    let rama_origen = rama_origen.trim().trim_end_matches('/');
    if !(rama_origen.eq_ignore_ascii_case(RAMA_MAIN) || rama_origen.eq_ignore_ascii_case(RAMA_DEV))
    {
        return Err(Error::Validacion(format!(
            "Solo se trasladan envíos directos de {RAMA_MAIN} o {RAMA_DEV}, no de {rama_origen}"
        )));
    }
    validar_destino_checkin(rama_tarea)?;
    if changesets.is_empty() {
        return Err(Error::Validacion("No hay envíos que trasladar".into()));
    }
    let mut orden: Vec<i64> = changesets.to_vec();
    orden.sort_unstable();
    orden.dedup();

    let pendientes = cambios_pendientes(estado, workspace)?;
    if !pendientes.is_empty() {
        return Err(Error::Validacion(format!(
            "Tienes {} cambio(s) sin enviar. Envíalos o deshazlos antes de trasladar los cambios",
            pendientes.len()
        )));
    }
    let rama_inicial = rama_actual_workspace(estado, workspace)?.rama;

    let resultado = (|| -> Resultado<Vec<i64>> {
        if !ya_en_la_rama {
            cambiar_a_rama(estado, workspace, rama_tarea)?;
            for cs in &orden {
                merge_y_checkin(
                    estado,
                    workspace,
                    *cs,
                    "--cherrypicking",
                    &format!("{comentario_traslado} (cs:{cs})"),
                )?;
            }
        }
        cambiar_a_rama(estado, workspace, rama_origen)?;
        let mut reversion = Vec::new();
        for cs in orden.iter().rev() {
            if let Some(nuevo) = merge_y_checkin(
                estado,
                workspace,
                *cs,
                "--subtractive",
                &format!("{comentario_reversion} (revierte cs:{cs})"),
            )? {
                reversion.push(nuevo);
            }
        }
        Ok(reversion)
    })();

    // Se intenta dejar el workspace donde estaba, también si algo falló.
    if cambios_pendientes(estado, workspace)
        .map(|p| p.is_empty())
        .unwrap_or(false)
    {
        let _ = cambiar_a_rama(estado, workspace, &rama_inicial);
    }
    resultado
}

/// `cm merge cs:<cs> <tipo>` (cherrypick o sustractivo) en la rama actual del
/// workspace, con vista previa primero, y check-in. `None` si no cambió nada.
fn merge_y_checkin(
    estado: &AppState,
    workspace: &Path,
    cs: i64,
    tipo: &str,
    comentario: &str,
) -> Resultado<Option<i64>> {
    let preview = Comando::cm()
        .args(["merge", &format!("cs:{cs}"), tipo, "--machinereadable"])
        .en(workspace)
        .ejecutar(estado)?;
    if tiene_conflicto_merge_preview(&preview.stdout)
        || tiene_conflicto_merge_preview(&preview.stderr)
    {
        return Err(Error::Validacion(format!(
            "Hay conflictos al trasladar el envío {cs}: resuélvelo en Unity VC y vuelve a intentarlo"
        )));
    }
    if !preview.exito() {
        let detalle = if preview.stderr.trim().is_empty() {
            preview.stdout.trim().to_string()
        } else {
            preview.stderr.trim().to_string()
        };
        return Err(Error::Cm(detalle));
    }
    let deshacer = || {
        let _ = Comando::cm()
            .args(["undo", "-r", "."])
            .en(workspace)
            .ejecutar(estado);
    };
    if let Err(e) = Comando::cm()
        .args([
            "merge",
            &format!("cs:{cs}"),
            tipo,
            "--merge",
            "--nointeractiveresolution",
        ])
        .en(workspace)
        .exigir_exito(estado)
    {
        deshacer();
        return Err(e);
    }
    if cambios_pendientes(estado, workspace)?.is_empty() {
        deshacer();
        return Ok(None);
    }
    // Sin `validar_destino_checkin`: en el sustractivo la rama es `main`/`dev`
    // (la excepción de #225, ver `trasladar_cambios_workspace`).
    if let Err(e) = Comando::cm()
        .args(["checkin", "--all", &format!("-c={comentario}")])
        .en(workspace)
        .exigir_exito(estado)
    {
        deshacer();
        return Err(e);
    }
    Ok(rama_actual_workspace(estado, workspace)?.changeset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinos_de_merge_desde_la_salida_de_cm() {
        // Salida real de `cm find merge "where dstbranch='br:/main/dev' …"
        // --format={dstchangeset} --nototal` en BranchBoard-Pruebas (2026-11-17).
        let destinos = interpretar_destinos_merge("2\r\n5\n8\n\n");
        assert_eq!(destinos.into_iter().collect::<Vec<_>>(), [2, 5, 8]);
        assert!(interpretar_destinos_merge("").is_empty());
    }

    #[test]
    fn nombre_de_la_rama() {
        assert_eq!(
            nombre_rama("T-101", "Sistema de combate del jugador").unwrap(),
            "T-101-sistema-de-combate-del-jugador"
        );
        assert_eq!(
            nombre_rama("T-101-1", "Modelo 3D: arma").unwrap(),
            "T-101-1-modelo-3d-arma"
        );
        assert_eq!(
            nombre_rama("T-7", "Animación ¡Súper!  rápida…").unwrap(),
            "T-7-animacion-super-rapida"
        );
        assert_eq!(nombre_rama("T-7", "¿?").unwrap(), "T-7");
        assert_eq!(
            nombre_rama("T-7", "Menú; rm -rf / && echo").unwrap(),
            "T-7-menu-rm-rf-echo",
            "nada de la shell sobrevive en el nombre"
        );
    }

    #[test]
    fn el_titulo_largo_se_corta_entre_palabras() {
        let n = nombre_rama("T-1", "una dos tres cuatro cinco seis siete ocho").unwrap();
        assert_eq!(n, "T-1-una-dos-tres-cuatro-cinco");
        let sin_espacios = nombre_rama("T-1", &"a".repeat(50)).unwrap();
        assert_eq!(sin_espacios.len(), "T-1-".len() + MAX_LARGO_TITULO);
    }

    #[test]
    fn id_invalido() {
        for id in ["", "101", "T-", "T-1a", "X-1", "T-1/2", "T--1", "/main"] {
            assert_eq!(
                nombre_rama(id, "x").unwrap_err().codigo(),
                "validacion",
                "{id}"
            );
        }
    }

    #[test]
    fn niveles_de_una_ruta() {
        assert_eq!(niveles("/main"), 1);
        assert_eq!(niveles("/main/dev"), 2);
        assert_eq!(niveles("/main/dev/T-1-a/T-1-1-b/"), 4);
    }

    #[test]
    fn tarea_general_cuelga_de_dev_y_subtarea_de_su_padre() {
        assert_eq!(ruta_rama_nueva(None, "T-1-a").unwrap(), "/main/dev/T-1-a");
        assert_eq!(
            ruta_rama_nueva(Some("/main/dev/T-1-a/"), "T-1-1-b").unwrap(),
            "/main/dev/T-1-a/T-1-1-b"
        );
        assert_eq!(
            ruta_rama_nueva(Some("/main/dev/T-1-a/T-1-1-b"), "T-1-1-1-c").unwrap(),
            "/main/dev/T-1-a/T-1-1-b/T-1-1-1-c"
        );
    }

    #[test]
    fn no_pasa_de_ocho_niveles() {
        let ocho = ruta_rama_nueva(Some("/main/dev/a/b/c/d/e"), "f").unwrap();
        assert_eq!(niveles(&ocho), 8);
        let error = ruta_rama_nueva(Some(&ocho), "g").unwrap_err();
        assert_eq!(error.codigo(), "validacion");
        assert!(error.to_string().contains("8 niveles"), "{error}");
    }

    fn tarea(id: &str, titulo: &str, rama: Option<&str>) -> TareaDeCadena {
        TareaDeCadena {
            id: id.into(),
            titulo: titulo.into(),
            rama: rama.map(String::from),
        }
    }

    #[test]
    fn la_cadena_crea_primero_la_rama_del_padre_que_falta() {
        // T-102 nunca se tomó; al tomar T-102-1 se crean las dos, de arriba abajo.
        let plan = planear_cadena(&[
            tarea("T-102", "IA de enemigo rastreador", None),
            tarea("T-102-1", "Animación de caminar", None),
        ])
        .unwrap();
        let rutas: Vec<(&str, &str)> = plan
            .iter()
            .map(|p| (p.ruta.as_str(), p.ruta_padre.as_str()))
            .collect();
        assert_eq!(
            rutas,
            [
                ("/main/dev/T-102-ia-de-enemigo-rastreador", "/main/dev"),
                (
                    "/main/dev/T-102-ia-de-enemigo-rastreador/T-102-1-animacion-de-caminar",
                    "/main/dev/T-102-ia-de-enemigo-rastreador"
                ),
            ]
        );
    }

    #[test]
    fn la_cadena_respeta_las_ramas_que_ya_existen() {
        let plan = planear_cadena(&[
            tarea("T-1", "a", Some("/main/dev/T-1-a")),
            tarea("T-1-1", "b", None),
            tarea("T-1-1-1", "c", None),
        ])
        .unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].ruta_padre, "/main/dev/T-1-a");
        assert_eq!(plan[1].ruta, "/main/dev/T-1-a/T-1-1-b/T-1-1-1-c");
        // Todo con rama: no hay nada que crear.
        assert!(
            planear_cadena(&[tarea("T-1", "a", Some("/main/dev/T-1-a"))])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn la_cadena_revisa_el_limite_antes_de_crear_nada() {
        let e = planear_cadena(&[
            tarea("T-1", "a", None),
            tarea("T-1-1", "b", None),
            tarea("T-1-1-1", "c", None),
            tarea("T-1-1-1-1", "d", None),
            tarea("T-1-1-1-1-1", "e", None),
            tarea("T-1-1-1-1-1-1", "f", None),
            tarea("T-1-1-1-1-1-1-1", "g", None),
        ])
        .unwrap_err();
        assert!(e.to_string().contains("8 niveles"), "{e}");
        assert_eq!(planear_cadena(&[]).unwrap_err().codigo(), "validacion");
    }

    #[test]
    fn la_padre_tiene_que_ser_rama_de_tarea() {
        for padre in ["/main", "/main/dev", "/main/devx/T-1", "/otra/T-1", ""] {
            assert_eq!(
                ruta_rama_nueva(Some(padre), "T-1-1").unwrap_err().codigo(),
                "validacion",
                "{padre}"
            );
        }
    }

    #[test]
    fn nunca_checkin_a_main_ni_a_dev() {
        for rama in ["/main", "/main/", "/main/dev", "/MAIN/DEV", " /main/dev/ "] {
            let e = validar_destino_checkin(rama).unwrap_err();
            assert_eq!(e.codigo(), "validacion", "{rama}");
        }
        assert!(validar_destino_checkin("/main/dev/T-1-a").is_ok());
        assert!(validar_destino_checkin("/main/dev/T-1-a/T-1-1-b").is_ok());
    }

    #[test]
    fn xml_de_pendientes_conserva_estado_ruta_y_movimientos() {
        let xml = r#"<StatusOutput><Changes>
            <Change><Type>CO</Type><Path>Assets\Materiales\LuzNevera.mat</Path><OldPath /></Change>
            <Change><Type>CH</Type><Path>Assets\Scripts\Cama &amp; lluvia.cs</Path><OldPath /></Change>
            <Change><Type>MV</Type><Path>Assets\Nuevo.cs</Path><OldPath>Assets\Anterior.cs</OldPath></Change>
            <Change><Type>LD</Type><Path>Assets\Borrado.cs</Path><OldPath /></Change>
        </Changes></StatusOutput>"#;
        let archivos = interpretar_pendientes_xml(xml).unwrap();
        assert_eq!(archivos.len(), 4);
        assert_eq!(archivos[0].estado, "CO");
        assert_eq!(archivos[1].ruta, "Assets/Scripts/Cama & lluvia.cs");
        assert_eq!(
            archivos[2].ruta_anterior.as_deref(),
            Some("Assets/Anterior.cs")
        );
        assert!(
            interpretar_pendientes_xml("<StatusOutput><Changes /></StatusOutput>")
                .unwrap()
                .is_empty()
        );
        assert!(interpretar_pendientes_xml("salida rota").is_err());
        assert!(interpretar_pendientes_xml("<StatusOutput />").is_err());
        assert!(interpretar_pendientes_xml("<StatusOutput><Changes><Change><Type>CH</Type><Path>C:/fuera/secreto</Path></Change></Changes></StatusOutput>").is_err());
    }

    #[test]
    fn xml_limpio_despues_de_checkin_puede_omitir_changes() {
        // Forma real de cm status --xml tras completar un check-in.
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<StatusOutput>
  <WorkspaceStatus><Status><RepSpec><Server>prueba@cloud</Server><Name>Prueba</Name></RepSpec><Changeset>127</Changeset></Status></WorkspaceStatus>
  <WkConfigType>Rama</WkConfigType>
  <WkConfigName>/main/dev/T-1@Prueba@prueba@cloud</WkConfigName>
</StatusOutput>"#;
        assert!(interpretar_pendientes_xml(xml).unwrap().is_empty());
        for invalido in ["<StatusOutput />", "<StatusOutput><WorkspaceStatus /></StatusOutput>",
            "<Otro><Changes /></Otro>",
            "<StatusOutput><WorkspaceStatus><Status><Changeset>no</Changeset></Status></WorkspaceStatus></StatusOutput>"] {
            assert!(interpretar_pendientes_xml(invalido).is_err(), "{invalido}");
        }
    }

    #[test]
    fn lista_de_pendientes() {
        let texto = "c:/ws/LEEME.txt\r\n\r\n  c:/ws/Assets/a.cs\n";
        assert_eq!(
            interpretar_pendientes(texto),
            ["c:/ws/LEEME.txt", "c:/ws/Assets/a.cs"]
        );
        assert_eq!(
            interpretar_pendientes_en(
                Path::new(r"C:\ws"),
                "c:\\ws\\LEEME.txt\r\nc:\\ws\\Assets\\Player.cs\n"
            ),
            ["LEEME.txt", "Assets/Player.cs"]
        );
        assert!(interpretar_pendientes("").is_empty());
    }

    #[test]
    fn cambiar_a_una_rama_rara_se_rechaza_sin_llamar_a_cm() {
        let estado = AppState::default();
        let e = cambiar_a_rama(&estado, Path::new("."), "dev; rm -rf x").unwrap_err();
        assert_eq!(e.codigo(), "validacion");
    }

    /// **Prueba en el entorno real** (CLAUDE.md), contra el repo de pruebas:
    /// crea una tarea general desde la cabeza de dev, su subtarea y una subtarea de
    /// subtarea; comprueba que la 6.ª no se crea; cambia un workspace temporal a
    /// la rama nueva con `cm switch`; y al final borra todo lo que creó.
    ///
    /// ```text
    /// BB_PRUEBA_ORG=MiguelM17 BB_PRUEBA_REPO=BranchBoard-Pruebas/BranchBoard-Pruebas \
    ///   cargo test --lib entorno_real_ramas -- --ignored --nocapture --test-threads=1
    /// ```
    #[test]
    #[ignore = "usa Unity VC de verdad: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
    fn entorno_real_ramas_de_tareas() {
        use crate::servidor::{conectar, LlaveroSistema};

        let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
        let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
        let repo_cm = format!("{repo}@{org}@unity");
        let estado = AppState::default();
        let email = crate::cm::lectura::whoami(&estado).expect("sin sesión de cm");
        let cliente = conectar(&estado, &LlaveroSistema, &email, &org).unwrap();
        let sufijo = chrono::Local::now().format("%H%M%S").to_string();
        let id = format!("T-9{sufijo}");
        let mut creadas: Vec<String> = Vec::new();

        let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Tarea general: desde la cabeza actual de dev.
            let dev = cliente
                .rama(&repo, RAMA_DEV)
                .unwrap()
                .expect("no hay /main/dev");
            let general =
                crear_rama_tarea(&cliente, &repo, None, &id, "Prueba #83 combate").unwrap();
            creadas.push(general.name.clone());
            println!(
                "creada {} (cs {}, dev en cs {})",
                general.name, general.head_changeset, dev.head_changeset
            );
            assert_eq!(general.name, format!("/main/dev/{id}-prueba-83-combate"));
            assert_eq!(
                general.head_changeset, dev.head_changeset,
                "nace de la cabeza de dev"
            );

            // Subtarea y subtarea de subtarea: hijas de su padre (niveles 4 y 5).
            let sub = crear_rama_tarea(
                &cliente,
                &repo,
                Some(&general.name),
                &format!("{id}-1"),
                "Arma",
            )
            .unwrap();
            creadas.push(sub.name.clone());
            let subsub = crear_rama_tarea(
                &cliente,
                &repo,
                Some(&sub.name),
                &format!("{id}-1-1"),
                "Mango",
            )
            .unwrap();
            creadas.push(subsub.name.clone());
            println!("creadas {} y {}", sub.name, subsub.name);
            assert_eq!(niveles(&subsub.name), 5);

            // Hasta el nivel 8, con títulos largos: el servidor acepta rutas así de hondas.
            let mut ultima = subsub.name.clone();
            let mut id_hondo = format!("{id}-1-1");
            for nivel in 6..=MAX_NIVELES {
                id_hondo.push_str("-1");
                let rama = crear_rama_tarea(
                    &cliente,
                    &repo,
                    Some(&ultima),
                    &id_hondo,
                    &format!("Nivel {nivel} con un título bien largo"),
                )
                .unwrap();
                creadas.push(rama.name.clone());
                assert_eq!(niveles(&rama.name), nivel);
                ultima = rama.name;
            }
            println!("creada {ultima}");

            // La 9.ª se rechaza antes de llamar al servidor.
            let e = crear_rama_tarea(
                &cliente,
                &repo,
                Some(&ultima),
                &format!("{id_hondo}-1"),
                "Nivel 9",
            )
            .unwrap_err();
            assert_eq!(e.codigo(), "validacion");
            assert!(cliente
                .rama(&repo, &format!("{ultima}/{id_hondo}-1-nivel-9"))
                .unwrap()
                .is_none());

            // Repetir la misma tarea: ya existe.
            let e = crear_rama_tarea(&cliente, &repo, None, &id, "Prueba #83 combate").unwrap_err();
            assert!(e.to_string().contains("ya existe"), "{e}");

            // Subtarea cuyo padre nunca se tomó: se crean las dos, el padre primero.
            let padre_id = format!("T-8{sufijo}");
            let cadena = vec![
                TareaDeCadena {
                    id: padre_id.clone(),
                    titulo: "Padre sin rama".into(),
                    rama: None,
                },
                TareaDeCadena {
                    id: format!("{padre_id}-1"),
                    titulo: "Hija".into(),
                    rama: None,
                },
            ];
            let hechas = crear_ramas_de_cadena(&cliente, &repo, &cadena).unwrap();
            creadas.extend(hechas.iter().map(|(_, r)| r.name.clone()));
            let nombres: Vec<&str> = hechas.iter().map(|(_, r)| r.name.as_str()).collect();
            println!("cadena creada: {nombres:?}");
            assert_eq!(
                nombres,
                [
                    format!("/main/dev/{padre_id}-padre-sin-rama"),
                    format!("/main/dev/{padre_id}-padre-sin-rama/{padre_id}-1-hija"),
                ]
            );
            assert_eq!(
                hechas[0].1.head_changeset, dev.head_changeset,
                "el padre nace de la cabeza de dev"
            );

            // Si se cortó a la mitad (el servidor ya las tiene, la BD no): se reusan.
            let otra_vez = crear_ramas_de_cadena(&cliente, &repo, &cadena).unwrap();
            assert_eq!(
                otra_vez.iter().map(|(_, r)| r.id).collect::<Vec<_>>(),
                hechas.iter().map(|(_, r)| r.id).collect::<Vec<_>>(),
                "reusó las mismas ramas"
            );
            // Con las ramas ya guardadas, no hay nada que crear.
            let guardadas: Vec<TareaDeCadena> = cadena
                .iter()
                .zip(&hechas)
                .map(|(t, (_, r))| TareaDeCadena {
                    rama: Some(r.name.clone()),
                    ..t.clone()
                })
                .collect();
            assert!(crear_ramas_de_cadena(&cliente, &repo, &guardadas)
                .unwrap()
                .is_empty());

            // cm switch en un workspace temporal.
            let carpeta = tempfile::tempdir().unwrap();
            let ws = format!("bb-prueba-83-{sufijo}");
            Comando::cm()
                .args(["workspace", "create"])
                .arg(&ws)
                .arg(carpeta.path().to_string_lossy().to_string())
                .arg(format!("rep:{repo_cm}"))
                .exigir_exito(&estado)
                .unwrap();
            let cambio = cambiar_a_rama(&estado, carpeta.path(), &sub.name);

            // Con un cambio sin check-in no se cambia, y no se queda esperando.
            let archivo = carpeta.path().join("pendiente-83.txt");
            std::fs::write(&archivo, "x").unwrap();
            Comando::cm()
                .arg("add")
                .arg(archivo.to_string_lossy().to_string())
                .en(carpeta.path())
                .exigir_exito(&estado)
                .unwrap();
            let inicio = std::time::Instant::now();
            let bloqueado = cambiar_a_rama(&estado, carpeta.path(), &general.name);
            let segundos = inicio.elapsed().as_secs();
            let sigue_en = rama_actual_workspace(&estado, carpeta.path()).map(|e| e.rama);
            let _ = Comando::cm()
                .args(["undo", "-r", "."])
                .en(carpeta.path())
                .ejecutar(&estado);

            let _ = Comando::cm()
                .args(["workspace", "delete"])
                .arg(carpeta.path().to_string_lossy().to_string())
                .ejecutar(&estado);
            let cambio = cambio.unwrap();
            println!("workspace cambiado a {}", cambio.rama);
            assert_eq!(cambio.rama, sub.name);
            let e = bloqueado.unwrap_err();
            println!("con cambio pendiente: {e} ({segundos} s)");
            assert_eq!(e.codigo(), "validacion");
            assert!(segundos < 30, "no se quedó esperando");
            assert_eq!(sigue_en.unwrap(), sub.name, "el workspace no se movió");
        }));

        // Limpieza: de la más profunda a la general.
        for rama in creadas.iter().rev() {
            let salida = Comando::cm()
                .args(["branch", "delete"])
                .arg(format!("br:{rama}@{repo_cm}"))
                .ejecutar(&estado)
                .unwrap();
            println!("borrada {rama}: {}", salida.exito());
        }
        if let Err(p) = resultado {
            std::panic::resume_unwind(p);
        }
    }

    #[test]
    fn parsea_cierre_de_rama_solo_con_merge_real_al_padre() {
        let salida = "cherrypick|4|br:/main/dev\ncherrypicksubtractive|5|/main/dev\nmerge|7|/main/dev/T-101\n";
        assert_eq!(parsear_ultimo_merge(salida, "/main/dev"), None);
        assert_eq!(parsear_ultimo_merge(salida, "/main/dev/T-101"), Some(7));
        assert_eq!(
            parsear_ultimo_merge("merge|3|br:/main/dev/\nmerge|9|br:/main/dev\n", "/main/dev"),
            Some(9)
        );
    }

    #[test]
    fn el_ultimo_merge_sale_de_la_lista_de_todo_el_repo() {
        // Salida real de `merges_del_repo` en BranchBoard-Pruebas, más casos inventados de borde.
        let todos = "br:/main/dev/T-101|merge|1|br:/main/dev\n\
                     br:/main/dev/T-102|merge|3|br:/main/dev\n\
                     br:/main/dev/T-104|merge|7|br:/main/dev\n\
                     br:/main/dev/T-104|merge|9|br:/main/dev\n\
                     br:/main/dev/T-104/Sub|merge|11|br:/main/dev/T-104\n\
                     br:/main/dev/T-105|cherrypick|12|br:/main/dev\n";
        assert_eq!(
            ultimo_merge_en(todos, "/main/dev/T-101", "/main/dev"),
            Some(1)
        );
        assert_eq!(
            ultimo_merge_en(todos, "/main/dev/t-104/", "/main/dev"),
            Some(9)
        );
        assert_eq!(
            ultimo_merge_en(todos, "/main/dev/T-104/Sub", "/main/dev/T-104"),
            Some(11)
        );
        assert_eq!(
            ultimo_merge_en(todos, "/main/dev/T-104/Sub", "/main/dev"),
            None
        );
        assert_eq!(ultimo_merge_en(todos, "/main/dev/T-105", "/main/dev"), None);
        assert_eq!(ultimo_merge_en(todos, "/main/dev/T-103", "/main/dev"), None);
        assert_eq!(ultimo_merge_en(todos, "/main/otra", "/main"), None);
    }

    #[test]
    fn cerrada_solo_sin_trabajo_despues_del_merge() {
        // Como CorreccionesEtapasBasicas1-6 en VirusTF: cs 121 unido a dev y es su último check-in.
        assert!(cerrada_sin_trabajo_despues(Some(121), Some(121), false));
        assert!(
            !cerrada_sin_trabajo_despues(Some(121), Some(121), true),
            "cambios sin check-in"
        );
        assert!(
            !cerrada_sin_trabajo_despues(Some(121), Some(125), false),
            "check-in después"
        );
        assert!(
            !cerrada_sin_trabajo_despues(None, Some(121), false),
            "nunca se unió"
        );
        assert!(
            cerrada_sin_trabajo_despues(Some(120), None, false),
            "unida y ya no está"
        );
        assert!(
            !cerrada_sin_trabajo_despues(Some(86), Some(127), false),
            "vacía, con el nombre de otra ya unida"
        );
    }

    #[test]
    fn llevar_cambios_detecta_choques_shelve_y_cabeza() {
        // Salidas reales de `cm` (BranchBoard-Pruebas, 2026-12-24).
        let diff = "A|\"/choque.txt\"|\"\"\nD|\"/Assets/Viejo\"|\"\"\nM|\"/b.txt\"|\"/a.txt\"\n";
        let p = |r: &[&str]| r.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            rutas_que_chocan(
                &p(&[
                    "Choque.txt",
                    "Assets/Viejo/x.cs",
                    "a.txt",
                    "Assets/Viejos.cs",
                    "libre.txt"
                ]),
                diff
            ),
            p(&["Choque.txt", "Assets/Viejo/x.cs", "a.txt"])
        );
        assert_eq!(
            rutas_de_diff(diff, false),
            p(&["choque.txt", "Assets/Viejo", "b.txt"])
        );
        assert_eq!(
            shelve_creado(
                "Modificado c:\\ws\\sh:x\nCreado shelve sh:21@Repo/Repo@Org@cloud (mount:'/')"
            ),
            Some(21)
        );
        assert_eq!(shelve_creado("Descargado choque.txt"), None);
        let ramas = "7|/main/otra/T-1-x\n580|/main/dev/T-1-x\n";
        assert_eq!(interpretar_cabeza(ramas, "/main/dev/t-1-X"), Some(580));
        assert_eq!(interpretar_cabeza(ramas, "/main/dev/T-1"), None);
    }

    #[test]
    fn parsea_archivos_diff_y_detecta_conflictos_en_preview() {
        let diff = "D|\"/Assets/Scripts\"|\"\"\nF|\"/Assets/Scripts/Player.cs\"|\"\"\nM|\"/Assets/EnemyNew.cs\"|\"/Assets/EnemyOld.cs\"\nB|/Assets\\Models\\Hero.fbx|\nF|/Assets/Scripts/Player.cs|\n";
        assert_eq!(
            parsear_archivos_diff(diff),
            vec![
                "Assets/EnemyNew.cs".to_string(),
                "Assets/EnemyOld.cs".to_string(),
                "Assets/Models/Hero.fbx".to_string(),
                "Assets/Scripts/Player.cs".to_string(),
            ]
        );
        let tmp = tempfile::tempdir().unwrap();
        assert!(validar_ruta_relativa_workspace(tmp.path(), "../secreto.txt").is_err());
        assert!(validar_ruta_relativa_workspace(tmp.path(), "Assets/Player.cs").is_ok());
        assert!(tiene_conflicto_merge_preview(
            "FILE_CONFLICT /Assets/Player.cs 1 2 3 4"
        ));
        assert!(tiene_conflicto_merge_preview("EVILTWIN_CONFLICT /x"));
        assert!(!tiene_conflicto_merge_preview(
            "Borrado (Subtractive de 26)"
        ));
    }
}
