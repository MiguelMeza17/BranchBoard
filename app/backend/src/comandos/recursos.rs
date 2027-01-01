//! Comandos para asignar archivos a una tarea (ver `recursos`). Todos leen el disco o usan `cm`: corren en
//! un hilo aparte para no congelar la ventana.

use tauri::{AppHandle, Manager, State};

use crate::error::{Error, Resultado};
use crate::estado::AppState;
use crate::recorte::Onda;
use crate::recursos::{
    self, ArchivoRevisado, Asignacion, Clase, DatosAsignacion, ElementoAssets, ListaAssets,
    ParteModelo, TextoScript,
};

/// Comprueba formato, contenido y tamaño de los archivos elegidos.
#[tauri::command(async)]
pub fn revisar_recursos(
    estado: State<'_, AppState>,
    archivos: Vec<String>,
    clases: Vec<Clase>,
) -> Resultado<Vec<ArchivoRevisado>> {
    recursos::revisar_en(&estado, &archivos, &clases)
}

#[tauri::command(async)]
pub fn listar_assets(estado: State<'_, AppState>, carpeta: String) -> Resultado<ListaAssets> {
    recursos::listar_en(&estado, &carpeta)
}

#[tauri::command(async)]
pub fn buscar_assets(
    estado: State<'_, AppState>,
    texto: String,
    clases: Vec<Clase>,
) -> Resultado<ListaAssets> {
    recursos::buscar_en(&estado, &texto, &clases)
}

/// `del_equipo`: la ruta es de un archivo que se va a asignar, no de `Assets`.
#[tauri::command(async)]
pub fn miniatura_recurso(
    estado: State<'_, AppState>,
    ruta: String,
    lado: u32,
    del_equipo: bool,
) -> Resultado<Option<String>> {
    recursos::miniatura_en(&estado, &ruta, lado, del_equipo)
}

/// Deja que la pantalla lea **solo ese archivo** por el protocolo `asset`, que lo manda por partes.
#[tauri::command(async)]
pub fn ruta_para_ver(
    app: AppHandle,
    estado: State<'_, AppState>,
    ruta: String,
    del_equipo: bool,
) -> Resultado<String> {
    let real = recursos::ruta_para_ver_en(&estado, &ruta, del_equipo)?;
    app.asset_protocol_scope()
        .allow_file(&real)
        .map_err(|e| Error::Archivos(e.to_string()))?;
    Ok(real)
}

/// Texturas y materiales que nombra un modelo y están cerca de él.
#[tauri::command(async)]
pub fn partes_modelo(
    estado: State<'_, AppState>,
    ruta: String,
    del_equipo: bool,
) -> Resultado<Vec<ParteModelo>> {
    recursos::partes_modelo_en(&estado, &ruta, del_equipo)
}

#[tauri::command(async)]
pub fn leer_script(
    estado: State<'_, AppState>,
    ruta: String,
    del_equipo: bool,
) -> Resultado<TextoScript> {
    recursos::leer_script_en(&estado, &ruta, del_equipo)
}

/// Lo mismo que `TextoScript::clases`, para el texto que se está editando.
#[tauri::command(async)]
pub fn clases_de_script(estado: State<'_, AppState>, texto: String) -> Resultado<Vec<String>> {
    recursos::clases_de_script_en(&estado, &texto)
}

#[tauri::command(async)]
pub fn onda_audio(estado: State<'_, AppState>, origen: String) -> Resultado<Onda> {
    recursos::onda_en(&estado, &origen)
}

#[tauri::command(async)]
pub fn recursos_de_tarea(
    estado: State<'_, AppState>,
    tarea_id: String,
) -> Resultado<Vec<ElementoAssets>> {
    recursos::de_tarea_en(&estado, &tarea_id)
}

#[tauri::command(async)]
pub fn asignar_recurso(
    estado: State<'_, AppState>,
    datos: DatosAsignacion,
) -> Resultado<Asignacion> {
    recursos::asignar_en(&estado, &datos)
}
