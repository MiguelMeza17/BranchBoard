//! Prueba con una ventana de verdad (se abre y se cierra sola en segundos), con ajustes en una carpeta
//! temporal: primera vez maximizada, cerrada pequeña vuelve pequeña, cerrada grande vuelve grande.
//! `cargo run --example probar_ventana_021`
use std::time::Duration;

use branchboard_lib::ventana;
use tauri::{LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    let carpeta = std::env::temp_dir().join(format!("bb-ventana-{}", std::process::id()));
    let c = carpeta.clone();
    tauri::Builder::default()
        .setup(move |app| {
            let app = app.handle().clone();
            std::thread::spawn(move || {
                let pausa = || std::thread::sleep(Duration::from_millis(900));
                let abrir = |n: &str| {
                    let w = WebviewWindowBuilder::new(
                        &app,
                        n,
                        WebviewUrl::External("about:blank".parse().unwrap()),
                    )
                    .title("Prueba de ventana")
                    .inner_size(1280.0, 800.0)
                    .visible(false)
                    .build()
                    .unwrap();
                    ventana::mostrar(&w, Some(&c));
                    pausa();
                    w
                };
                let cerrar = |n: &str| {
                    ventana::guardar(&app.get_webview_window(n).unwrap(), &c);
                };
                let logico = |w: &tauri::WebviewWindow| {
                    w.inner_size()
                        .unwrap()
                        .to_logical::<f64>(w.scale_factor().unwrap())
                };
                let mut ok = true;
                let mut ver = |que: &str, bien: bool| {
                    ok &= bien;
                    println!("{} {que}", if bien { "OK" } else { "FALLA" });
                };

                let a = abrir("a");
                ver(
                    "primera vez: visible y maximizada",
                    a.is_visible().unwrap() && a.is_maximized().unwrap(),
                );
                a.unmaximize().unwrap();
                pausa();
                a.set_size(LogicalSize::new(1000.0, 650.0)).unwrap();
                pausa();
                cerrar("a");
                let b = abrir("b");
                let t = logico(&b);
                ver(
                    &format!(
                        "cerrada pequeña: vuelve pequeña ({:.0}x{:.0})",
                        t.width, t.height
                    ),
                    !b.is_maximized().unwrap()
                        && (t.width - 1000.0).abs() < 3.0
                        && (t.height - 650.0).abs() < 3.0,
                );
                b.maximize().unwrap();
                pausa();
                cerrar("b");
                let d = abrir("d");
                ver(
                    "cerrada grande: vuelve maximizada",
                    d.is_maximized().unwrap(),
                );
                d.minimize().unwrap();
                pausa();
                cerrar("d");
                ver(
                    "cerrada minimizada: conserva lo anterior",
                    ventana::leer(&c).maximizada,
                );
                d.unminimize().unwrap();
                d.unmaximize().unwrap();
                pausa();
                let t = logico(&d);
                ver(
                    &format!(
                        "al reducirla recupera su tamaño ({:.0}x{:.0})",
                        t.width, t.height
                    ),
                    (t.width - 1000.0).abs() < 3.0,
                );
                app.exit(if ok { 0 } else { 1 });
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap()
        .run(|_, _| {});
}
