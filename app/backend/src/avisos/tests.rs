use chrono::TimeZone;

use super::*;
use crate::db::Db;
use crate::notificaciones::emitir_si_falta;

const YO: &str = "ana@estudio.com";
const LEO: &str = "leo@estudio.com";

fn base() -> (tempfile::TempDir, Db) {
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::abrir(&tmp.path().join("p.db")).unwrap();
    for (correo, rol) in [(YO, Rol::Desarrollador), (LEO, Rol::Lider)] {
        crate::identidad::equipo::alta_de_prueba(db.conexion(), correo, rol, "2026-12-01");
    }
    (tmp, db)
}

fn momento(dia: u32, hora: u32) -> DateTime<Local> {
    Local.with_ymd_and_hms(2026, 12, dia, hora, 0, 0).unwrap()
}

fn noti(id: &str, tipo: TipoNotificacion, para: &str, tarea: Option<&str>) -> Notificacion {
    Notificacion {
        id: id.into(),
        tipo,
        para: para.into(),
        titulo: format!("título {id}"),
        cuerpo: "cuerpo".into(),
        leida: false,
        // Vieja a propósito: lo que manda es el orden de llegada.
        fecha: "2020-01-01T00:00:00.000Z".into(),
        tarea_id: tarea.map(str::to_string),
        accionable: false,
    }
}

#[test]
fn avisa_una_vez_lo_nuevo_y_nunca_el_historial() {
    let (_tmp, db) = base();
    let c = db.conexion();
    let p = Preferencias::default();
    let mut m = Marcas::default();
    let ver =
        |m: &mut Marcas| recolectar(c, YO, Rol::Desarrollador, &p, m, momento(30, 12)).unwrap();
    emitir_si_falta(
        c,
        &noti("viejo", TipoNotificacion::TareaAsignada, YO, Some("T-1")),
    )
    .unwrap();
    assert!(ver(&mut m).is_empty());

    emitir_si_falta(
        c,
        &noti("a", TipoNotificacion::TareaAsignada, YO, Some("T-2")),
    )
    .unwrap();
    emitir_si_falta(
        c,
        &noti("ajena", TipoNotificacion::TareaAsignada, LEO, Some("T-3")),
    )
    .unwrap();
    let avisos = ver(&mut m);
    assert_eq!(avisos.len(), 1);
    assert_eq!(
        (avisos[0].categoria, avisos[0].destino.as_str()),
        ("asignada", "tarea/T-2")
    );
    assert!(ver(&mut m).is_empty());

    // Una base restaurada con menos filas no deja la marca adelante.
    m.notificacion = Some(9_999);
    assert!(ver(&mut m).is_empty());
    emitir_si_falta(
        c,
        &noti("b", TipoNotificacion::TareaAsignada, YO, Some("T-4")),
    )
    .unwrap();
    assert_eq!(ver(&mut m).len(), 1);
}

#[test]
fn respeta_el_rol_y_lo_apagado_sin_guardarlo_para_despues() {
    let (_tmp, db) = base();
    let c = db.conexion();
    let mut m = Marcas::default();
    let mut p = Preferencias::default();
    recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12)).unwrap();

    // Aunque la fila exista (antes era Líder), un Desarrollador no recibe lo de aprobar.
    emitir_si_falta(
        c,
        &noti("a", TipoNotificacion::AprobacionTarea, YO, Some("T-1")),
    )
    .unwrap();
    assert!(
        recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12))
            .unwrap()
            .is_empty()
    );

    p.apagadas.insert("asignada".into());
    emitir_si_falta(
        c,
        &noti("b", TipoNotificacion::TareaAsignada, YO, Some("T-1")),
    )
    .unwrap();
    assert!(
        recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12))
            .unwrap()
            .is_empty()
    );
    p.apagadas.clear();
    assert!(
        recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12))
            .unwrap()
            .is_empty()
    );

    let ids = |rol| {
        categorias(rol)
            .into_iter()
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };
    for solo_lider in ["aprobar", "solicitudes", "reabierta"] {
        assert!(ids(Rol::Lider).contains(&solo_lider));
        assert!(!ids(Rol::Desarrollador).contains(&solo_lider));
        assert!(!ids(Rol::Tester).contains(&solo_lider));
    }
    assert!(ids(Rol::Administrador).contains(&"base_datos"));
    assert!(!ids(Rol::Lider).contains(&"base_datos"));
}

#[test]
fn chat_junta_por_conversacion_y_puede_ocultar_el_texto() {
    let (_tmp, db) = base();
    let c = db.conexion();
    let mut m = Marcas::default();
    let mut p = Preferencias::default();
    recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12)).unwrap();
    crate::chat::enviar(c, LEO, YO, "hola", "2026-12-30T12:00:00.000Z").unwrap();
    crate::chat::enviar(c, LEO, YO, "¿estás?", "2026-12-30T12:00:01.000Z").unwrap();
    crate::chat::enviar(c, YO, LEO, "sí", "2026-12-30T12:00:02.000Z").unwrap();
    let mut otra = m.clone();
    let avisos = recolectar(c, YO, Rol::Desarrollador, &p, &mut m, momento(30, 12)).unwrap();
    assert_eq!(avisos.len(), 1);
    assert!(
        avisos[0].titulo.ends_with("te escribió (2 mensajes)"),
        "{}",
        avisos[0].titulo
    );
    assert_eq!(avisos[0].cuerpo, "¿estás?");
    assert_eq!(
        destino_valido(&avisos[0].destino).as_deref(),
        Some("chat/leo@estudio.com")
    );

    p.ocultar_texto = true;
    let avisos = recolectar(c, YO, Rol::Desarrollador, &p, &mut otra, momento(30, 12)).unwrap();
    assert_eq!(avisos[0].cuerpo, "");
}

#[test]
fn resumen_una_vez_por_semana_desde_el_lunes_a_las_9() {
    let (_tmp, db) = base();
    let c = db.conexion();
    let mut hecha = db_tareas::Tarea::nueva(
        "T-1",
        "Hecha",
        crate::modelo::TipoTarea::Scripting,
        LEO,
        "2026-12-01",
    );
    hecha.estado = EstadoTarea::Terminada;
    hecha.asignado_a = Some(YO.into());
    hecha.fecha_completada = Some("2026-12-23".into());
    db_tareas::insertar(c, &hecha).unwrap();
    db_tareas::insertar(
        c,
        &db_tareas::Tarea::nueva(
            "T-2",
            "Falta",
            crate::modelo::TipoTarea::Scripting,
            LEO,
            "2026-12-01",
        ),
    )
    .unwrap();
    let mut m = Marcas::default();
    // La primera semana solo marca el comienzo. El 28 de diciembre de 2026 es lunes.
    assert!(
        de_semana(c, YO, Rol::Desarrollador, &mut m, momento(23, 12))
            .unwrap()
            .is_none()
    );
    assert!(de_semana(c, YO, Rol::Desarrollador, &mut m, momento(28, 8))
        .unwrap()
        .is_none());
    let a = de_semana(c, YO, Rol::Desarrollador, &mut m, momento(28, 9))
        .unwrap()
        .unwrap();
    assert_eq!(a.destino, "avance");
    assert_eq!(
        a.cuerpo,
        "Terminaste 1 tarea la semana pasada. El proyecto va en 1 de 2 (50 %)."
    );
    assert!(de_semana(c, YO, Rol::Desarrollador, &mut m, momento(30, 9))
        .unwrap()
        .is_none());
}

#[test]
fn fechas_de_hoy_y_manana_solo_de_lo_mio_y_una_vez_al_dia() {
    let (_tmp, db) = base();
    let c = db.conexion();
    for (id, mia, fecha) in [
        ("T-1", true, "2026-12-31"),
        ("T-2", true, "2027-01-05"),
        ("T-3", false, "2026-12-30"),
    ] {
        let mut t = db_tareas::Tarea::nueva(
            id,
            id,
            crate::modelo::TipoTarea::Scripting,
            LEO,
            "2026-12-01",
        );
        t.con_fecha = true;
        t.fecha_limite = Some(fecha.into());
        t.asignado_a = mia.then(|| YO.to_string());
        db_tareas::insertar(c, &t).unwrap();
    }
    let mut m = Marcas::default();
    let hoy = momento(30, 10).date_naive();
    let a = de_fechas(c, YO, &mut m, hoy).unwrap();
    assert_eq!(
        a.iter().map(|a| a.titulo.as_str()).collect::<Vec<_>>(),
        ["T-1 termina mañana"]
    );
    assert!(de_fechas(c, YO, &mut m, hoy).unwrap().is_empty());
    let a = de_fechas(c, YO, &mut m, hoy + Duration::days(1)).unwrap();
    assert_eq!(a[0].titulo, "T-1 termina hoy");
    assert_eq!(m.fechas.len(), 1);
}

#[test]
fn equipo_y_solicitudes_solo_lo_que_cambio() {
    let par = |id: &str| (id.to_string(), id.to_string());
    let mut m = Marcas::default();
    assert!(de_equipo(&[par("ana")], &mut m).is_empty());
    assert_eq!(de_equipo(&[par("ana"), par("leo")], &mut m).len(), 1);
    assert!(de_equipo(&[par("leo")], &mut m).is_empty());
    // Una solicitud que ya esperaba sí se avisa la primera vez.
    assert_eq!(de_solicitudes(&[par("zoe")], &mut m).len(), 1);
    assert!(de_solicitudes(&[par("zoe")], &mut m).is_empty());
}

#[test]
fn descanso_cruza_la_medianoche_y_valida_las_horas() {
    let mut p = Preferencias {
        descanso: true,
        ..Default::default()
    };
    let h = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    assert!(p.descansando(h(23, 0)) && p.descansando(h(6, 59)));
    assert!(!p.descansando(h(7, 0)) && !p.descansando(h(21, 59)));
    p.descanso_desde = "13:00".into();
    p.descanso_hasta = "14:00".into();
    assert!(p.descansando(h(13, 30)) && !p.descansando(h(23, 0)));
    p.descanso_desde = "25:00".into();
    assert!(!p.descansando(h(13, 30)));
    assert!(p.validar().is_err());
    let apagados = Preferencias {
        segundo_plano: true,
        abrir_con_windows: true,
        ..Default::default()
    };
    let apagados = apagados.validar().unwrap();
    assert!(!apagados.segundo_plano && !apagados.abrir_con_windows);
}

#[test]
fn enlaces_solo_a_destinos_conocidos_y_texto_escapado() {
    for bueno in ["usuarios", "avance/", "tarea/T-104-2"] {
        assert!(destino_valido(bueno).is_some(), "{bueno}");
    }
    for malo in [
        "",
        "otra",
        "tarea/",
        "tarea/../x",
        "tarea/T-1?x=1",
        "chat/***",
        "usuarios/x",
        "https://x.y",
    ] {
        assert!(destino_valido(malo).is_none(), "{malo}");
    }
    let args = [
        "app.exe".to_string(),
        format!("{}://usuarios/", windows::ESQUEMA),
    ];
    assert_eq!(
        windows::destino_de_argumentos(&args).as_deref(),
        Some("usuarios")
    );
    let xml = windows::xml(&Aviso {
        categoria: "chat",
        titulo: "<b> & \"x\"\u{1}".into(),
        cuerpo: "ñ".repeat(300),
        destino: "inicio".into(),
    });
    assert!(xml.contains("&lt;b&gt; &amp; &quot;x&quot;<"));
    assert!(xml.contains(&format!("{}…", "ñ".repeat(200))));
}

#[test]
fn muchos_salen_como_uno_y_lo_guardado_se_lee_igual() {
    let uno = |i: usize| Aviso {
        categoria: "asignada",
        titulo: format!("n{i}"),
        cuerpo: String::new(),
        destino: "inicio".into(),
    };
    assert_eq!(agrupar((0..3).map(uno).collect()).len(), 3);
    let junto = agrupar((0..5).map(uno).collect());
    assert_eq!(
        (junto.len(), junto[0].titulo.as_str()),
        (1, "Tienes 5 novedades")
    );

    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(leer(tmp.path()), Preferencias::default());
    let p = Preferencias {
        activos: true,
        ..Default::default()
    };
    escribir(tmp.path(), &p).unwrap();
    assert_eq!(leer(tmp.path()), p);
    std::fs::write(tmp.path().join(ARCHIVO), "{roto").unwrap();
    assert!(!leer(tmp.path()).activos);
}
