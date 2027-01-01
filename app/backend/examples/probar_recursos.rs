//! Qué reproduce y abre de verdad el WebView2 de este equipo, con la CSP y el protocolo `asset` de la app.
//! Ventana oculta, perfil temporal y sin sonido. `carpeta`: archivos de prueba.
//! `cargo run --example probar_recursos --features tauri/custom-protocol -- <carpeta>` (después de `npm run build`)
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const PRUEBA: &str = r#"
(async () => {
  const urls = __URLS__;
  const nombre = (u) => decodeURIComponent(u).split(/[\\/]/).pop();
  const salida = [];
  const espera = (ms) => new Promise((r) => setTimeout(r, ms));
  for (const u of urls) {
    const n = nombre(u);
    if (/\.(fbx|glb|obj)$/.test(n)) {
      try { salida.push(`${n}: leido ${(await (await fetch(u)).arrayBuffer()).byteLength} bytes`); } catch (e) { salida.push(`${n}: FALLA ${e}`); }
      continue;
    }
    if (/\.png$/.test(n)) {
      const i = new Image(); i.crossOrigin = 'anonymous'; i.src = u;
      try {
        await i.decode();
        const gl = document.createElement('canvas').getContext('webgl2');
        gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, i);
        salida.push(`${n}: textura ${i.naturalWidth}x${i.naturalHeight}, error de webgl ${gl.getError()}`);
      } catch (e) { salida.push(`${n}: FALLA ${e}`); }
      continue;
    }
    const m = document.createElement('video'); m.muted = true; m.src = u; document.body.append(m);
    let falla = null; m.onerror = () => { falla = m.error?.message || 'error'; };
    m.play().catch((e) => { falla ??= String(e); });
    for (let i = 0; i < 40 && !falla && m.currentTime < 0.5; i++) await espera(100);
    const t = m.currentTime; m.currentTime = 2; await espera(400);
    salida.push(t >= 0.5 ? `${n}: REPRODUCE dura ${m.duration.toFixed(1)} s, imagen ${m.videoWidth}x${m.videoHeight}, salto a 2 s: ${m.currentTime >= 2}` : `${n}: no (${falla ?? 'no avanza'})`);
    m.removeAttribute('src'); m.load(); m.remove();
  }
  document.title = 'FIN\n' + salida.join('\n');
})();
"#;

fn main() {
    let carpeta = std::env::args().nth(1).expect("falta la carpeta");
    let perfil = std::env::temp_dir().join(format!("bb-recursos-{}", std::process::id()));
    let mut contexto = tauri::generate_context!();
    contexto.config_mut().identifier = "dev.branchboard.prueba".into();
    contexto.config_mut().app.windows.clear();
    let p = perfil.clone();
    tauri::Builder::default()
        .setup(move |app| {
            let mut rutas: Vec<_> = std::fs::read_dir(&carpeta)?
                .flatten()
                .map(|e| e.path())
                .collect();
            rutas.sort();
            let urls: Vec<String> = rutas
                .iter()
                .map(|r| {
                    app.asset_protocol_scope().allow_file(r).unwrap();
                    let texto = r.to_string_lossy();
                    let codigo = percent_encoding::utf8_percent_encode(
                        &texto,
                        percent_encoding::NON_ALPHANUMERIC,
                    );
                    format!("http://asset.localhost/{codigo}")
                })
                .collect();
            let prueba = PRUEBA.replace("__URLS__", &serde_json::to_string(&urls)?);
            let lanzada = std::sync::atomic::AtomicBool::new(false);
            WebviewWindowBuilder::new(app, "prueba", WebviewUrl::App("index.html".into()))
                .visible(false)
                .data_directory(p.clone())
                .on_page_load(move |w, e| {
                    let lista = matches!(e.event(), tauri::webview::PageLoadEvent::Finished);
                    if lista && !lanzada.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        w.eval(&prueba).unwrap();
                    }
                })
                .on_document_title_changed(|w, titulo| {
                    if let Some(resultado) = titulo.strip_prefix("FIN") {
                        println!("{resultado}");
                        w.app_handle().exit(0);
                    }
                })
                .build()?;
            let app = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(120));
                println!("sin respuesta");
                app.exit(1);
            });
            Ok(())
        })
        .run(contexto)
        .unwrap();
}
