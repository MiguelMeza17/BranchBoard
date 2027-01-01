use super::*;
use crate::recorte::tests::{png, wav};

fn proyecto() -> tempfile::TempDir {
    let ws = tempfile::tempdir().unwrap();
    fs::create_dir_all(ws.path().join("Assets/Arte/Íconos")).unwrap();
    fs::create_dir_all(ws.path().join("Assets/Sonidos")).unwrap();
    fs::create_dir_all(ws.path().join("Library")).unwrap();
    fs::write(ws.path().join("Library/secreto.png"), png(4, 4)).unwrap();
    fs::write(ws.path().join("Assets/Arte/Hoja.png"), png(200, 100)).unwrap();
    fs::write(ws.path().join("Assets/Arte/Hoja.png.meta"), "guid: viejo").unwrap();
    fs::write(ws.path().join("Assets/Arte/Leer.txt"), "hola").unwrap();
    fs::write(ws.path().join("Assets/Sonidos/hoja.wav"), wav()).unwrap();
    ws
}

/// Lo mínimo que se reconoce como MP4 (no tiene imagen).
fn mp4() -> Vec<u8> {
    b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2\0\0\0\x08mdat".to_vec()
}

const SCRIPT: &str = "\u{feff}using UnityEngine;\r\n\r\npublic class Jugador : MonoBehaviour\r\n{\r\n    // ñandú\r\n}\r\n";
const OBJ: &[u8] = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

fn nombres(l: &ListaAssets) -> Vec<&str> {
    l.elementos.iter().map(|e| e.nombre.as_str()).collect()
}

#[test]
fn lista_carpetas_primero_y_sin_los_meta() {
    let ws = proyecto();
    let raiz = listar(ws.path(), "Assets").unwrap();
    assert_eq!(nombres(&raiz), ["Arte", "Sonidos"]);
    let arte = listar(ws.path(), "Assets/Arte").unwrap();
    assert_eq!(nombres(&arte), ["Íconos", "Hoja.png", "Leer.txt"]);
    assert_eq!(arte.elementos[1].ruta, "Assets/Arte/Hoja.png");
    assert_eq!(arte.elementos[1].clase, Some(Clase::Imagen));
    assert_eq!(arte.elementos[2].clase, None);
    assert!(!arte.recortada);
}

#[test]
fn nada_sale_de_assets() {
    let ws = proyecto();
    for mala in [
        "",
        "Library",
        "Assets/../Library",
        "../",
        "C:/Windows",
        "Assets/NoExiste",
        "AssetsFalsa",
    ] {
        assert!(listar(ws.path(), mala).is_err(), "{mala}");
    }
    assert!(dentro_de_assets(ws.path(), "Assets/../Library/secreto.png").is_err());
}

#[cfg(windows)]
#[test]
fn un_enlace_hacia_afuera_no_se_sigue() {
    let ws = proyecto();
    let enlace = ws.path().join("Assets").join("Atajo");
    // Una unión de carpetas no pide permisos de administrador.
    let hecho = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&enlace)
        .arg(ws.path().join("Library"))
        .output()
        .unwrap();
    assert!(hecho.status.success());
    assert!(listar(ws.path(), "Assets/Atajo").is_err());
    assert!(dentro_de_assets(ws.path(), "Assets/Atajo/secreto.png").is_err());
    assert_eq!(
        nombres(&listar(ws.path(), "Assets").unwrap()),
        ["Arte", "Sonidos"]
    );
    let hallados = buscar(ws.path(), "secreto", &[Clase::Imagen]).unwrap();
    assert!(hallados.elementos.is_empty());
}

#[test]
fn busca_carpetas_y_archivos_del_tipo_sin_importar_tildes() {
    let ws = proyecto();
    let hoja = buscar(ws.path(), "HOJA", &[Clase::Imagen]).unwrap();
    assert_eq!(nombres(&hoja), ["Hoja.png"]);
    let sonido = buscar(ws.path(), "hoja", &[Clase::Audio]).unwrap();
    assert_eq!(nombres(&sonido), ["hoja.wav"]);
    let iconos = buscar(ws.path(), "icono", &[Clase::Imagen]).unwrap();
    assert_eq!(iconos.elementos[0].ruta, "Assets/Arte/Íconos");
    let nada = buscar(ws.path(), "  ", &[Clase::Imagen]).unwrap();
    assert!(nada.elementos.is_empty());
}

#[test]
fn solo_entra_el_formato_de_la_tarea_y_de_verdad() {
    let d = tempfile::tempdir().unwrap();
    let archivo = |nombre: &str, bytes: &[u8]| {
        let r = d.path().join(nombre);
        fs::write(&r, bytes).unwrap();
        r.to_string_lossy().into_owned()
    };
    let de = Clase::de_tarea;
    let foto = archivo("foto.PNG", &png(20, 10));
    let audio = archivo("paso.wav", &wav());
    let video = archivo("intro.mp4", &mp4());
    let script = archivo("Jugador.cs", SCRIPT.as_bytes());
    let modelo = archivo("caja.obj", OBJ);
    let (_, revisada) = revisar_origen(&foto, de(TipoTarea::Imagen)).unwrap();
    assert_eq!((revisada.ancho, revisada.alto), (Some(20), Some(10)));
    assert_eq!(revisada.sin_recorte, None);
    let (_, sonido) = revisar_origen(&audio, de(TipoTarea::Musica)).unwrap();
    assert_eq!(sonido.sin_recorte, None);
    assert!(revisar_origen(&script, de(TipoTarea::Scripting)).is_ok());
    // Animación: modelos y videos. Modelado 3D: el modelo con sus texturas.
    for (archivo, tipo, entra) in [
        (&video, TipoTarea::Video, true),
        (&video, TipoTarea::Animacion, true),
        (&modelo, TipoTarea::Animacion, true),
        (&modelo, TipoTarea::Modelado3D, true),
        (&foto, TipoTarea::Modelado3D, true),
        (&foto, TipoTarea::Animacion, false),
        (&video, TipoTarea::Modelado3D, false),
        (&audio, TipoTarea::Imagen, false),
        (&foto, TipoTarea::Testing, false),
    ] {
        assert_eq!(
            revisar_origen(archivo, de(tipo)).is_ok(),
            entra,
            "{archivo} en {tipo:?}"
        );
    }
    let error = revisar_origen(&audio, de(TipoTarea::Imagen)).unwrap_err();
    assert!(error.to_string().contains("no va en esta tarea"));
    for (falso, tipo) in [
        ("virus.png", TipoTarea::Imagen),
        ("virus.cs", TipoTarea::Scripting),
        ("virus.fbx", TipoTarea::Modelado3D),
    ] {
        let falso = archivo(falso, b"MZ\x90\0programa");
        let error = revisar_origen(&falso, de(tipo)).unwrap_err();
        assert!(error.to_string().contains("no es de verdad"));
    }
    assert!(revisar_origen(&archivo("vacio.mp3", b""), &[Clase::Audio]).is_err());
    assert!(revisar_origen(&d.path().to_string_lossy(), &[Clase::Imagen]).is_err());
    // Lo que no se puede abrir entra, pero sin recorte y con el motivo.
    let psd = archivo("capas.psd", b"8BPS\0\x01");
    let (_, psd) = revisar_origen(&psd, &[Clase::Imagen]).unwrap();
    assert!(psd.sin_recorte.unwrap().contains(".psd"));
    let aif = archivo("tema.aif", b"FORM\0\0\0\0AIFF");
    let (_, aif) = revisar_origen(&aif, &[Clase::Audio]).unwrap();
    assert!(aif.sin_recorte.is_some());
}

#[test]
fn las_firmas_cubren_todas_las_extensiones() {
    // Una extensión sin firma se rechazaría siempre: con estas muestras pasan todas.
    let mut mod_ = vec![0u8; 1080];
    mod_.extend(b"M.K.");
    let mut s3m = vec![0u8; 44];
    s3m.extend(b"SCRM");
    let mut tga = vec![0u8; 20];
    (tga[2], tga[16]) = (2, 32);
    let muestra = |ext: &str| -> Vec<u8> {
        match ext {
            "png" => png(1, 1),
            "jpg" | "jpeg" => b"\xff\xd8\xff\xe0".to_vec(),
            "bmp" => b"BM".to_vec(),
            "gif" => b"GIF89a".to_vec(),
            "tga" => tga.clone(),
            "tif" | "tiff" => b"II*\0".to_vec(),
            "psd" => b"8BPS".to_vec(),
            "exr" => b"\x76\x2f\x31\x01".to_vec(),
            "hdr" => b"#?RADIANCE".to_vec(),
            "iff" => b"FORM".to_vec(),
            "ico" => b"\0\0\x01\0".to_vec(),
            "svg" => b"<?xml version='1.0'?><SVG/>".to_vec(),
            "webp" => b"RIFF\0\0\0\0WEBP".to_vec(),
            "mp3" => b"\xff\xfb\x90".to_vec(),
            "ogg" | "ogv" => b"OggS".to_vec(),
            "wav" => wav(),
            "aif" | "aiff" => b"FORM\0\0\0\0AIFF".to_vec(),
            "mod" => mod_.clone(),
            "it" => b"IMPM".to_vec(),
            "s3m" => s3m.clone(),
            "xm" => b"Extended Module: x".to_vec(),
            "mp4" | "m4v" | "mov" => mp4(),
            "webm" => b"\x1a\x45\xdf\xa3".to_vec(),
            "avi" => b"RIFF\0\0\0\0AVI ".to_vec(),
            "wmv" | "asf" => b"\x30\x26\xb2\x75".to_vec(),
            "mpg" | "mpeg" => b"\0\0\x01\xba".to_vec(),
            "dv" => b"\x1f\x07\0".to_vec(),
            "fbx" => b"Kaydara FBX Binary  \0".to_vec(),
            "glb" => b"glTF\x02\0\0\0".to_vec(),
            "gltf" => b"{\"asset\":{}}".to_vec(),
            "dae" => b"<?xml?><COLLADA>".to_vec(),
            "blend" => b"BLENDER-v400".to_vec(),
            "obj" | "mtl" => OBJ.to_vec(),
            _ => SCRIPT.as_bytes().to_vec(),
        }
    };
    for clase in Clase::TODAS {
        for ext in clase.extensiones() {
            assert!(contenido_corresponde(ext, &muestra(ext)), ".{ext}");
            assert!(!contenido_corresponde(ext, b"MZ\x90\0"), ".{ext}");
        }
    }
    assert!(!contenido_corresponde("exe", b"hola"));
}

#[test]
fn nombres_que_no_sirven() {
    for malo in [
        "",
        " a.png",
        "a/b.png",
        "..\\a.png",
        "con.png",
        "LPT1.png",
        ".oculto.png",
        "a.png.",
        "a?.png",
        "a.png.meta",
    ] {
        assert!(validar_nombre(malo).is_err(), "{malo}");
    }
    assert!(validar_nombre("Fondo mañana (2).png").is_ok());
}

#[test]
fn guardar_no_pisa_y_al_reemplazar_conserva_el_meta() {
    let ws = proyecto();
    let arte = ws.path().join("Assets/Arte");
    let origen = ws.path().join("nueva.png");
    fs::write(&origen, png(7, 7)).unwrap();
    let copia = |salida: &mut File| copiar_entero(&origen, salida);

    // Uno nuevo lleva su `.meta` con un identificador de 32 cifras.
    let nuevo = arte.join("Nueva.png");
    let nuevos = poner(&nuevo, false, copia).unwrap();
    assert_eq!(
        fs::read(&nuevo).unwrap(),
        png(7, 7),
        "sin recorte, idéntico"
    );
    let meta = fs::read_to_string(con_meta(&nuevo)).unwrap();
    let guid = meta.lines().nth(1).unwrap().strip_prefix("guid: ").unwrap();
    assert!(guid.len() == 32 && guid.chars().all(|c| c.is_ascii_hexdigit()));

    // Si aparece otro con ese nombre, no se pisa ni se toca su `.meta`.
    let hoja = arte.join("Hoja.png");
    assert!(poner(&hoja, false, copia).is_err());
    assert_eq!(fs::read(&hoja).unwrap(), png(200, 100));
    // Si falla a la mitad, el que estaba queda igual.
    assert!(poner(&hoja, true, |_| Err(Error::SinPermiso)).is_err());
    assert_eq!(fs::read(&hoja).unwrap(), png(200, 100));
    poner(&hoja, true, copia).unwrap();
    assert_eq!(fs::read(&hoja).unwrap(), png(7, 7));
    assert_eq!(fs::read_to_string(con_meta(&hoja)).unwrap(), "guid: viejo");

    deshacer(&nuevos);
    assert!(!nuevo.exists() && !con_meta(&nuevo).exists());
    let sobras = fs::read_dir(&arte)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".branchboard"))
        .count();
    assert_eq!(sobras, 0, "no quedan temporales");
    fs::write(arte.join("Hoja 2.png"), "x").unwrap();
    assert_eq!(nombre_libre(&arte, "Hoja.png", Clase::Imagen), "Hoja 3.png");
    assert_eq!(nombre_libre(&arte, "Leer.cs", Clase::Script), "Leer2.cs");
}

#[test]
fn se_agregan_el_archivo_su_meta_y_las_carpetas_nuevas() {
    let nuevos: Vec<String> = [
        "Assets/Arte",
        "Assets/Arte.meta",
        "Assets/Arte/Hoja.png",
        "Assets/Arte/Hoja.png.meta",
        "Assets/Arte/Otra.png",
        "Assets/Artefacto.png",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(para_agregar("Assets/Arte/Hoja.png", &nuevos), nuevos[..4]);
}

#[test]
fn miniaturas_solo_de_lo_que_se_puede_dibujar() {
    let ws = proyecto();
    let url = miniatura(&ws.path().join("Assets/Arte/Hoja.png"), 100).unwrap();
    let bytes = B64
        .decode(url.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    let chica = image::load_from_memory(&bytes).unwrap();
    assert_eq!((chica.width(), chica.height()), (100, 50));
    for (nombre, contenido) in [("a.psd", "8BPS"), ("rota.png", "no es una imagen")] {
        let f = ws.path().join(nombre);
        fs::write(&f, contenido).unwrap();
        assert!(miniatura(&f, 100).is_none(), "{nombre}");
    }
}

#[test]
fn lee_scripts_en_cualquier_codificacion_y_corta_los_enormes() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("Jugador.cs");
    let sin_marca = SCRIPT.trim_start_matches('\u{feff}');
    let utf16: Vec<u8> = SCRIPT
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    for bytes in [SCRIPT.as_bytes(), sin_marca.as_bytes(), &utf16] {
        fs::write(&f, bytes).unwrap();
        let t = leer_script(&f).unwrap();
        assert_eq!(t.texto, sin_marca);
        assert_eq!(t.aviso, None);
        assert_eq!(t.clases, ["Jugador"]);
    }
    fs::write(&f, b"// a\xf1o").unwrap();
    let t = leer_script(&f).unwrap();
    assert!(t.texto == "// año" && t.editable && t.aviso.unwrap().contains("UTF-8"));
    // UTF-16 a medias: no se sabe qué dice, así que no se edita.
    fs::write(&f, b"\xff\xfea\0b").unwrap();
    assert!(!leer_script(&f).unwrap().editable);
    assert!(script_editado(&f, "x").is_err());
    // El corte cae en la mitad de una ñ (dos bytes) y no se daña nada.
    for largo in ["ñ", "añ"] {
        fs::write(&f, format!("{}\n", largo.repeat(90)).repeat(8_000)).unwrap();
        let t = leer_script(&f).unwrap();
        assert!(!t.editable && t.aviso.unwrap().contains("Es muy largo"));
        assert!(
            script_editado(&f, &t.texto).is_err(),
            "se perdería el resto"
        );
        assert!(t.texto.lines().all(|l| l == largo.repeat(90)));
        assert!(t.texto.lines().count() <= MAX_LINEAS);
    }
}

#[test]
fn un_script_editado_conserva_codificacion_marca_y_saltos() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("Jugador.cs");
    let antes = "// año\nclass A {\n}\n";
    let despues = "// año\n// niño\nclass B {\n}\n";
    let le = |t: &str| {
        [
            vec![0xff, 0xfe],
            codificar(t, Codificacion::Utf16Le).unwrap(),
        ]
        .concat()
    };
    let be = |t: &str| {
        [
            vec![0xfe, 0xff],
            codificar(t, Codificacion::Utf16Be).unwrap(),
        ]
        .concat()
    };
    let ansi = |t: &str| codificar(t, Codificacion::Windows1252).unwrap();
    let marca = |t: &str| [b"\xef\xbb\xbf", t.as_bytes()].concat();
    let sin = |t: &str| t.as_bytes().to_vec();
    type Forma<'a> = &'a dyn Fn(&str) -> Vec<u8>;
    let formas: [Forma; 5] = [&sin, &marca, &le, &be, &ansi];
    for (i, forma) in formas.iter().enumerate() {
        for salto in ["\n", "\r\n", "\r"] {
            let original = forma(&antes.replace('\n', salto));
            fs::write(&f, &original).unwrap();
            assert!(leer_script(&f).unwrap().editable);
            let caso = format!("forma {i}, salto {salto:?}");
            // Sin cambios sale idéntico; editado, solo cambia lo editado. El original no se toca.
            assert_eq!(script_editado(&f, antes).unwrap(), original, "{caso}");
            assert_eq!(
                script_editado(&f, despues).unwrap(),
                forma(&despues.replace('\n', salto)),
                "{caso}"
            );
            assert_eq!(fs::read(&f).unwrap(), original, "{caso}");
        }
    }
    // Todos los bytes de Windows-1252 van y vuelven; una letra que no existe ahí se avisa.
    let todos: Vec<u8> = (1..=255).filter(|b| *b != b'\r').collect();
    fs::write(&f, &todos).unwrap();
    let t = leer_script(&f).unwrap().texto;
    assert_eq!(script_editado(&f, &t).unwrap(), todos);
    let error = script_editado(&f, "// 你").unwrap_err().to_string();
    assert!(error.contains('你'), "{error}");
    assert!(script_editado(&f, "a\0b").is_err());
    fs::write(&f, "a").unwrap();
    let enorme = "a".repeat(Clase::Script.tamano_maximo() as usize + 1);
    assert!(script_editado(&f, &enorme).is_err());
}

#[test]
fn los_saltos_mezclados_solo_cambian_donde_se_edito() {
    let original = "a\r\nb\nc\r\nd\ne\r\n";
    for (editado, queda) in [
        ("a\nb\nc\nd\ne\n", original),
        // Editar o comentar líneas sin agregar ninguna: cada una con el suyo.
        ("// a\nb\nc\n// d\ne\n", "// a\r\nb\nc\r\n// d\ne\r\n"),
        ("a\nb\nnueva\nc\nd\ne\n", "a\r\nb\nnueva\r\nc\r\nd\ne\r\n"),
        ("a\nd\ne\n", "a\r\nd\ne\r\n"),
        ("a\nb\nc\nd\ne\nf", "a\r\nb\nc\r\nd\ne\r\nf"),
        ("", ""),
    ] {
        assert_eq!(con_sus_saltos(original, editado), queda, "{editado:?}");
        // Si llega con `\r\n` da lo mismo.
        assert_eq!(
            con_sus_saltos(original, &editado.replace('\n', "\r\n")),
            queda
        );
    }
    assert_eq!(con_sus_saltos("", "a\nb"), "a\r\nb");
    assert_eq!(con_sus_saltos("a\nb", "a\nb\nc\n"), "a\nb\nc\n");
}

#[test]
fn encuentra_las_clases_que_van_en_un_objeto() {
    let texto = r#"
        // class Falsa : MonoBehaviour {}
        /* class Otra : MonoBehaviour {} */
        class Datos { string s = "class Mentira : MonoBehaviour {"; }
        public abstract class Base : MonoBehaviour { }
        [RequireComponent(typeof(Rigidbody))]
        public sealed class Jugador : UnityEngine.MonoBehaviour, IVida { }
        public partial class Enemigo
            : MonoBehaviour
        { }
        class Config : ScriptableObject { }
    "#;
    assert_eq!(clases_unity(texto), ["Jugador", "Enemigo"]);
}

#[test]
fn los_archivos_de_la_tarea_son_los_de_su_tipo_que_siguen_ahi() {
    let ws = proyecto();
    let rutas = [
        "Assets/Arte/Hoja.png",
        "Assets/Arte/Hoja.png.meta",
        "Assets/Arte/Borrada.png",
        "Assets/Sonidos/hoja.wav",
        "Library/secreto.png",
    ];
    let lista = elementos_de(ws.path(), &[Clase::Imagen], rutas.map(String::from));
    assert_eq!(lista.len(), 1);
    assert_eq!(lista[0].ruta, "Assets/Arte/Hoja.png");
}

/// Repite lo que falló solo por no poder conectarse a Unity VC; cualquier otro error pasa tal cual.
fn con_red<T>(mut hacer: impl FnMut() -> Resultado<T>) -> Resultado<T> {
    for _ in 0..4 {
        match hacer() {
            Err(e) if e.to_string().contains("Failed to connect") => {
                println!("sin conexión, se repite");
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
            otro => return otro,
        }
    }
    hacer()
}

/// **Prueba en el entorno real** (CLAUDE.md): en `BranchBoard-Pruebas`, con una tarea tomada de cada tipo,
/// guarda un archivo en `Assets` (y un recorte de la imagen y del audio), comprueba que guardar no hace
/// ningún check-in, que no pisa ni sale de la rama, lo envía y lo vuelve a encontrar. Borra sus ramas y su
/// workspace.
#[test]
#[ignore = "usa Unity VC real: correr a mano con BB_PRUEBA_ORG y BB_PRUEBA_REPO"]
fn entorno_real_asignar_recursos() {
    use crate::cm::Comando;
    use crate::comandos::acceso::entrar_como_dueno_en;
    use crate::comandos::tareas::{hacer_checkin_en, tomar_en};
    use crate::modelo::{ahora_iso, hoy_local, Rol};
    use crate::tareas::{crear, AutorTarea, DatosNuevaTarea};

    let org = std::env::var("BB_PRUEBA_ORG").expect("falta BB_PRUEBA_ORG");
    let repo = std::env::var("BB_PRUEBA_REPO").expect("falta BB_PRUEBA_REPO");
    let sufijo = chrono::Local::now().format("%H%M%S").to_string();
    let repo_cm = format!("{repo}@{org}@unity");
    let estado = AppState::default();
    let ws = tempfile::tempdir().unwrap();
    let datos = tempfile::tempdir().unwrap();
    let mios = tempfile::tempdir().unwrap();
    let ruta_ws = ws.path().to_string_lossy().to_string();
    let mut creadas: Vec<String> = Vec::new();
    Comando::cm()
        .args(["workspace", "create"])
        .arg(format!("bb-prueba-recursos-{sufijo}"))
        .arg(&ruta_ws)
        .arg(format!("rep:{repo_cm}"))
        .exigir_exito(&estado)
        .unwrap();

    let resultado = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        entrar_como_dueno_en(&estado, datos.path(), ws.path()).unwrap();
        let admin = estado.exigir_permiso("tomar_tarea").unwrap().email;
        let casos = [
            (TipoTarea::Imagen, "prueba.png", png(20, 10)),
            (TipoTarea::Audio, "prueba.wav", wav()),
            (TipoTarea::Video, "prueba.mp4", mp4()),
            (
                TipoTarea::Scripting,
                "Jugador.cs",
                SCRIPT.as_bytes().to_vec(),
            ),
            (TipoTarea::Modelado3D, "caja.obj", OBJ.to_vec()),
        ];
        let mut anterior: Option<String> = None;
        for (tipo, nombre, contenido) in casos {
            let origen = mios.path().join(nombre);
            fs::write(&origen, &contenido).unwrap();
            let tarea = estado
                .con_db(|db| {
                    crear(
                        db.conexion(),
                        &AutorTarea {
                            email: &admin,
                            rol: Rol::Administrador,
                        },
                        &DatosNuevaTarea {
                            titulo: format!("Recursos {nombre} {sufijo}"),
                            detalles: String::new(),
                            tipo,
                            tarea_padre_id: None,
                            sprint_id: None,
                            backlog_id: None,
                            con_fecha: false,
                            fecha_limite: None,
                        },
                        &ahora_iso(),
                        &hoy_local(),
                    )
                })
                .unwrap();
            let carpeta = format!("Assets/Prueba{sufijo}");
            let pedido = DatosAsignacion {
                tarea_id: tarea.id.clone(),
                origen: origen.to_string_lossy().into_owned(),
                carpeta: carpeta.clone(),
                nombre: None,
                reemplazar: false,
                recorte: None,
                texto: None,
            };
            assert!(
                asignar_en(&estado, &pedido).is_err(),
                "sin rama no se guarda nada"
            );
            let rama = con_red(|| tomar_en(&estado, &tarea.id)).unwrap()[0]
                .rama_asociada
                .clone()
                .unwrap();
            creadas.push(rama.clone());
            // El repositorio de pruebas no tiene por qué traer esa carpeta.
            fs::create_dir_all(ws.path().join(&carpeta)).unwrap();

            // La carpeta está ahora en la rama de esta tarea: a la anterior ya no se le puede guardar.
            if let Some(otra) = &anterior {
                let de_otra = DatosAsignacion {
                    tarea_id: otra.clone(),
                    ..pedido.clone()
                };
                assert!(asignar_en(&estado, &de_otra).is_err());
            }
            let afuera = DatosAsignacion {
                carpeta: "Assets/..".into(),
                ..pedido.clone()
            };
            assert!(asignar_en(&estado, &afuera).is_err());

            let antes = con_red(|| rama_actual_workspace(&estado, ws.path()))
                .unwrap()
                .changeset;
            let ruta = format!("{carpeta}/{nombre}");
            assert_eq!(
                con_red(|| asignar_en(&estado, &pedido)).unwrap(),
                Asignacion::Guardado { ruta: ruta.clone() }
            );
            assert_eq!(fs::read(ws.path().join(&ruta)).unwrap(), contenido);
            let pendientes = con_red(|| ramas::cambios_pendientes(&estado, ws.path())).unwrap();
            assert!(pendientes.contains(&ruta), "{pendientes:?}");
            assert!(pendientes.contains(&format!("{ruta}.meta")));

            let repetido = con_red(|| asignar_en(&estado, &pedido)).unwrap();
            assert!(matches!(repetido, Asignacion::Existe { .. }));

            let recorte = match tipo {
                TipoTarea::Imagen => Some(Recorte::Imagen {
                    x: 5,
                    y: 2,
                    ancho: 8,
                    alto: 6,
                }),
                TipoTarea::Audio => Some(Recorte::Audio {
                    desde: 0.25,
                    hasta: 0.75,
                }),
                _ => None,
            };
            let guardados = match tipo {
                TipoTarea::Imagen | TipoTarea::Audio | TipoTarea::Scripting => 2,
                _ => 1,
            };
            if tipo == TipoTarea::Scripting {
                let texto = SCRIPT
                    .trim_start_matches('\u{feff}')
                    .replace("\r\n", "\n")
                    .replace("class Jugador", "// editado: año\nclass JugadorEditado");
                // Con el mismo nombre no pisa el que ya está.
                let editado = DatosAsignacion {
                    texto: Some(texto.clone()),
                    ..pedido.clone()
                };
                assert!(matches!(
                    con_red(|| asignar_en(&estado, &editado)).unwrap(),
                    Asignacion::Existe { .. }
                ));
                assert_eq!(fs::read(ws.path().join(&ruta)).unwrap(), contenido);
                let editado = DatosAsignacion {
                    nombre: Some("JugadorEditado.cs".into()),
                    ..editado
                };
                con_red(|| asignar_en(&estado, &editado)).unwrap();
                let hecho = fs::read(ws.path().join(&carpeta).join("JugadorEditado.cs")).unwrap();
                assert_eq!(hecho, script_editado(&origen, &texto).unwrap());
                assert!(hecho.starts_with("\u{feff}".as_bytes()));
                assert!(String::from_utf8(hecho)
                    .unwrap()
                    .contains("// editado: año"));
                assert_eq!(fs::read(&origen).unwrap(), contenido, "original intacto");
            } else {
                let otra_clase = DatosAsignacion {
                    texto: Some("x".into()),
                    reemplazar: true,
                    ..pedido.clone()
                };
                assert!(asignar_en(&estado, &otra_clase).is_err());
            }
            if recorte.is_some() {
                let pedazo = format!("Pedazo.{}", extension(nombre));
                con_red(|| {
                    asignar_en(
                        &estado,
                        &DatosAsignacion {
                            recorte,
                            nombre: Some(pedazo.clone()),
                            ..pedido.clone()
                        },
                    )
                })
                .unwrap();
                let hecho = ws.path().join(&carpeta).join(pedazo);
                if tipo == TipoTarea::Imagen {
                    let img = image::open(&hecho).unwrap();
                    assert_eq!((img.width(), img.height()), (8, 6));
                } else {
                    let o = recorte::onda(&hecho).unwrap();
                    assert!((o.duracion - 0.5).abs() < 0.001);
                }
                assert_eq!(fs::read(&origen).unwrap(), contenido, "original intacto");
            }
            let ahora = con_red(|| rama_actual_workspace(&estado, ws.path()))
                .unwrap()
                .changeset;
            assert_eq!(antes, ahora, "guardar no hace ningún envío");
            let sin_enviar = con_red(|| de_tarea_en(&estado, &tarea.id)).unwrap();
            assert_eq!(sin_enviar.len(), guardados, "sin enviar ya aparecen");

            con_red(|| hacer_checkin_en(&estado, &rama, "Archivo asignado", "", tipo)).unwrap();
            assert!(con_red(|| ramas::cambios_pendientes(&estado, ws.path()))
                .unwrap()
                .is_empty());
            let enviados = con_red(|| de_tarea_en(&estado, &tarea.id)).unwrap();
            assert_eq!(enviados.len(), guardados, "enviados siguen apareciendo");
            assert!(enviados.iter().any(|e| e.ruta == ruta));

            // Reemplazar uno ya enviado deja un cambio, con el mismo `.meta`.
            let meta = fs::read(ws.path().join(format!("{ruta}.meta"))).unwrap();
            let mut otro = contenido.clone();
            otro.extend(b"    ");
            fs::write(&origen, &otro).unwrap();
            let reemplazo = DatosAsignacion {
                reemplazar: true,
                ..pedido.clone()
            };
            con_red(|| asignar_en(&estado, &reemplazo)).unwrap();
            assert_eq!(fs::read(ws.path().join(&ruta)).unwrap(), otro);
            assert_eq!(
                fs::read(ws.path().join(format!("{ruta}.meta"))).unwrap(),
                meta
            );
            assert_eq!(
                con_red(|| ramas::cambios_pendientes(&estado, ws.path())).unwrap(),
                std::slice::from_ref(&ruta)
            );
            con_red(|| ramas::descartar_cambios_pendientes(&estado, ws.path())).unwrap();
            anterior = Some(tarea.id);
        }
        con_red(|| ramas::cambiar_a_rama(&estado, ws.path(), ramas::RAMA_DEV)).unwrap();
    }));

    estado.cerrar_proyecto();
    let _ = Comando::cm()
        .args(["workspace", "delete"])
        .arg(&ruta_ws)
        .ejecutar(&estado);
    for rama in creadas.iter().rev() {
        // Un corte de conexión no debe dejar ramas de prueba en el repositorio.
        let borrada = (0..6).any(|i| {
            std::thread::sleep(std::time::Duration::from_secs(i * 3));
            Comando::cm()
                .args(["branch", "delete", "--delete-changesets"])
                .arg(format!("br:{rama}@{repo_cm}"))
                .ejecutar(&estado)
                .is_ok_and(|s| s.exito())
        });
        println!("limpieza {rama}: {borrada}");
    }
    if let Err(p) = resultado {
        std::panic::resume_unwind(p);
    }
}

#[test]
fn encuentra_las_texturas_que_nombra_un_modelo() {
    let ws = proyecto();
    let assets = ws.path().join("Assets");
    for d in ["Modelos/Cofre/Mat", "Modelos/Texturas"] {
        fs::create_dir_all(assets.join(d)).unwrap();
    }
    let poner = |r: &str, b: &[u8]| fs::write(assets.join(r), b).unwrap();
    poner("Modelos/Cofre/cofre.obj", b"mtllib Cofre.mtl\nv 0 0 0\n");
    poner(
        "Modelos/Cofre/Mat/cofre.mtl",
        b"newmtl a\r\nmap_Kd -s 1 1 1 madera vieja.PNG\r\nmap_Bump C:\\arte\\hierro.tga\r\n",
    );
    poner("Modelos/Texturas/Madera vieja.png", &png(2, 2));
    poner("Modelos/Texturas/hierro.tga", b"x");
    poner("Modelos/Texturas/vieja.png.txt", b"x");
    poner("Modelos/Texturas/otra.png", &png(2, 2));
    poner("hierro.tga", b"lejos");
    let raiz = raiz(ws.path()).unwrap();
    let modelo = raiz.join("Modelos").join("Cofre").join("cofre.obj");
    let mut rutas: Vec<_> = partes_modelo(&modelo, Some(&raiz))
        .unwrap()
        .into_iter()
        .map(|p| p.ruta)
        .collect();
    rutas.sort();
    assert_eq!(
        rutas,
        [
            "Assets/Modelos/Cofre/Mat/cofre.mtl",
            "Assets/Modelos/Texturas/Madera vieja.png",
            "Assets/Modelos/Texturas/hierro.tga",
        ]
    );

    // Un modelo en la raíz de Assets no deja mirar las carpetas de al lado (Library).
    poner(
        "suelto.fbx",
        b"Kaydara FBX Binary  \0\x0c\0\0\0secreto.png\0",
    );
    assert!(partes_modelo(&raiz.join("suelto.fbx"), Some(&raiz))
        .unwrap()
        .is_empty());
}

#[test]
fn lee_los_nombres_en_binario_y_con_codigos() {
    let fbx = b"Kaydara\0S\x16\0\0\0..\\Texturas\\Piel Azul.TGA\0\x01piel.png";
    assert_eq!(nombres_citados(fbx), ["piel azul.tga", "piel.png"]);
    let gltf =
        br#"{"images":[{"uri":"tex/Piel%20Azul.png"},{"uri":"data:image/png;base64,AA=="}]}"#;
    assert_eq!(nombres_citados(gltf), ["piel azul.png"]);
    assert!(nombres_citados(b"version 1.0 a.exe .").is_empty());
    assert!(lo_cita("map_kd piel.png", "piel.png") && !lo_cita("mipiel.png", "piel.png"));
}
