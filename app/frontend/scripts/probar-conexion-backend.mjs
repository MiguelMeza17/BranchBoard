import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { build } from 'vite';

// Las acciones del store en la app de escritorio (Tauri simulado). Por cada caso: llama una sola vez al
// comando correcto, con los argumentos que pide su función de Rust; no cambia la pantalla antes de la
// respuesta; y si el comando falla, avisa y deja todo como estaba.
//
// Para agregar una acción: un objeto más en `casos`.
//   accion(get)     llama a la acción
//   comando, args   lo que tiene que recibir el backend
//   responde        lo que devuelve el comando (con la forma del tipo de Rust)
//   bien(get)       comprueba la pantalla cuando el comando confirma
//   antes?          estado del store propio del caso
//   lecturas?       respuesta de los comandos de lectura después de confirmar (ej. listar_tareas)
//   silencioso?     true si al confirmar no muestra aviso

const YO = 'admin@example.test', OTRA = 'dev@example.test';
const RAMA = '/main/dev/T-1-a';
const tarea = (id, extra = {}) => ({
  id, titulo: id, detalles: '', tipo: 'Scripting', tarea_padre_id: null, estado: 'por hacer', asignado_a: null,
  rama_asociada: null, creado_por: YO, sprint_id: null, backlog_id: null, eliminada: false, pendiente_aprobacion: false,
  edicion_pendiente: false, fecha_completada: null, reaperturas: 0, ...extra,
});
const prestamo = (extra = {}) => ({
  id: 'CT-1', tarea_id: 'T-1', origen_id: 'T-2', hash: '7', autor: YO, fecha: '2026-12-30T10:00:00Z',
  archivos: ['Assets/a.cs'], archivos_tocados: [], quitado_en: null, quitado_por: null, changeset_merge: 9, ...extra,
});
const commit = (tarea_id, hash) => ({ id: `C-${hash}`, tarea_id, hash, mensaje: 'x', tipo: 'Scripting', autor: YO, fecha: '2026-12-30T10:00:00Z' });
const sprint = (id, con_fecha) => ({
  id, nombre: id, descripcion: '', con_fecha, fecha_inicio: '2026-12-30', duracion_dias: con_fecha ? 7 : null,
  fecha_fin: con_fecha ? '2027-01-06' : null, cerrado: false, fecha_cierre_real: null, creado_por: YO,
});
const mia = (extra = {}) => tarea('T-1', { asignado_a: YO, rama_asociada: RAMA, ...extra });
const la = (get, id) => get().tareas.find((t) => t.id === id);

const casos = [
  {
    nombre: 'tomarTarea', antes: { tareas: [tarea('T-1')] },
    accion: (get) => get().tomarTarea('T-1', YO),
    comando: 'tomar_tarea', args: { id: 'T-1', llevarCambios: false },
    responde: [mia()], silencioso: true,
    bien: (get) => { assert.equal(la(get, 'T-1').asignado_a, YO); assert.equal(get().ramaWorkspace, RAMA); },
  },
  {
    nombre: 'asignarTarea', antes: { tareas: [tarea('T-1')] },
    accion: (get) => get().asignarTarea('T-1', OTRA),
    comando: 'asignar_tarea', args: { id: 'T-1', email: OTRA },
    responde: [mia({ asignado_a: OTRA })],
    bien: (get) => { assert.equal(la(get, 'T-1').asignado_a, OTRA); assert.equal(get().ramaWorkspace, null, 'no cambia mi carpeta'); },
  },
  {
    nombre: 'desasignarTarea', antes: { tareas: [mia({ estado: 'en producción' })] },
    accion: (get) => get().desasignarTarea('T-1'),
    comando: 'desasignar_tarea', args: { id: 'T-1' },
    responde: mia({ asignado_a: null }), lecturas: { listar_tareas: [mia({ asignado_a: null })] }, silencioso: true,
    bien: (get) => { assert.equal(la(get, 'T-1').asignado_a, null); assert.equal(la(get, 'T-1').estado, 'por hacer'); },
  },
  {
    nombre: 'moverTarea', antes: { tareas: [mia()] },
    accion: (get) => get().moverTarea('T-1', 'en revisión'),
    comando: 'cambiar_estado', args: { id: 'T-1', nuevoEstado: 'en revisión' },
    responde: { tareas: [mia({ estado: 'en revisión' })], aviso_prestamos: [] }, silencioso: true,
    bien: (get) => assert.equal(la(get, 'T-1').estado, 'en revisión'),
  },
  {
    nombre: 'borrarProgreso',
    antes: { tareas: [mia({ estado: 'en producción' })], commits: [commit('T-1', '5')], cambiosTraidos: [prestamo()] },
    accion: (get) => get().borrarProgreso('T-1'),
    comando: 'borrar_progreso', args: { id: 'T-1' },
    responde: [mia()], lecturas: { listar_tareas: [mia()] },
    bien: (get) => {
      assert.equal(la(get, 'T-1').estado, 'por hacer');
      assert.deepEqual(get().commits, []);
      assert.deepEqual(get().cambiosTraidos, []);
    },
  },
  {
    nombre: 'proponerEdicion', antes: { tareas: [tarea('T-1')] },
    accion: (get) => get().proponerEdicion('T-1', { titulo: 'Nuevo', detalles: 'd' }),
    comando: 'proponer_edicion', args: { id: 'T-1', titulo: 'Nuevo', detalles: 'd', motivo: null },
    responde: {
      tarea: tarea('T-1', { titulo: 'Nuevo', detalles: 'd', edicion_pendiente: true }),
      edicion: { id: 'EP-1', tarea_id: 'T-1', campos_nuevos: { titulo: 'Nuevo', detalles: 'd' }, campos_anteriores: { titulo: 'T-1', detalles: '' }, motivo: null, creado_por: YO, fecha: '2026-12-30' },
    },
    bien: (get) => { assert.equal(la(get, 'T-1').titulo, 'Nuevo'); assert.equal(get().edicionesPendientes.length, 1); },
  },
  {
    nombre: 'reabrirTarea', antes: { tareas: [mia({ estado: 'terminada', fecha_completada: '2026-12-29' })] },
    accion: (get) => get().reabrirTarea('T-1', 'Falta algo'),
    comando: 'reabrir_tarea', args: { id: 'T-1', motivo: 'Falta algo' },
    responde: mia({ estado: 'en revisión', reaperturas: 1 }), lecturas: { listar_tareas: [mia({ estado: 'en revisión', reaperturas: 1 })] },
    bien: (get) => { assert.equal(la(get, 'T-1').estado, 'en revisión'); assert.match(get().toast.msg, /1\/3/); },
  },
  {
    nombre: 'crearSprint', antes: { sprints: [] },
    accion: (get) => get().crearSprint('Uno', '', true, 7),
    comando: 'crear_sprint', args: { nombre: 'Uno', descripcion: '', conFecha: true, duracionDias: 7 },
    responde: sprint('SP-1', true),
    bien: (get) => assert.deepEqual(get().sprints.map((s) => s.id), ['SP-1']),
  },
  {
    nombre: 'crearSprint (backlog)', antes: { sprints: [] },
    accion: (get) => get().crearSprint('Arte', '', false, null),
    comando: 'crear_sprint', args: { nombre: 'Arte', descripcion: '', conFecha: false, duracionDias: null },
    responde: sprint('BL-1', false),
    bien: (get) => assert.deepEqual(get().sprints.map((s) => s.id), ['BL-1']),
  },
  {
    nombre: 'asignarTareaASprint', antes: { tareas: [tarea('T-1')] },
    accion: (get) => get().asignarTareaASprint('T-1', 'SP-1'),
    comando: 'asignar_tarea_a_sprint', args: { tareaId: 'T-1', sprintId: 'SP-1' },
    responde: tarea('T-1', { sprint_id: 'SP-1' }), silencioso: true,
    bien: (get) => assert.equal(la(get, 'T-1').sprint_id, 'SP-1'),
  },
  {
    nombre: 'asignarTareaABacklog (quitar)', antes: { tareas: [tarea('T-1', { backlog_id: 'BL-1' })] },
    accion: (get) => get().asignarTareaABacklog('T-1', null),
    comando: 'asignar_tarea_a_backlog', args: { tareaId: 'T-1', backlogId: null },
    responde: tarea('T-1'), silencioso: true,
    bien: (get) => assert.equal(la(get, 'T-1').backlog_id, null),
  },
  {
    nombre: 'asignarBacklogASprint', antes: { tareas: [tarea('T-1'), tarea('T-2')], sprints: [sprint('SP-1', true)] },
    accion: (get) => get().asignarBacklogASprint(null, 'SP-1'),
    comando: 'asignar_backlog_a_sprint', args: { backlogId: null, sprintId: 'SP-1' },
    responde: [tarea('T-1', { sprint_id: 'SP-1' }), tarea('T-2', { sprint_id: 'SP-1' })],
    bien: (get) => { assert.ok(get().tareas.every((t) => t.sprint_id === 'SP-1')); assert.match(get().toast.msg, /2 tareas/); },
  },
  {
    nombre: 'traerCambios', antes: { tareas: [mia(), tarea('T-2', { estado: 'terminada' })] },
    accion: (get) => get().traerCambios('T-1', RAMA, 'T-2', '7'),
    comando: 'traer_cambios', args: { destinoId: 'T-1', origenId: 'T-2', hash: '7' },
    responde: prestamo(), lecturas: { listar_cambios_prestados: [prestamo()], listar_tareas: [mia(), tarea('T-2', { estado: 'terminada' })] },
    bien: (get) => assert.deepEqual(get().cambiosTraidos.map((c) => c.id), ['CT-1']),
  },
  {
    nombre: 'quitarCambiosTraidos', antes: { tareas: [mia()], cambiosTraidos: [prestamo()] },
    accion: (get) => get().quitarCambiosTraidos('CT-1'),
    comando: 'devolver_cambios_prestados', args: { prestamoId: 'CT-1' },
    responde: prestamo({ quitado_en: '2026-12-30T11:00:00Z', quitado_por: YO }),
    lecturas: { listar_cambios_prestados: [prestamo({ quitado_en: '2026-12-30T11:00:00Z', quitado_por: YO })], listar_tareas: [mia()] },
    bien: (get) => assert.equal(get().cambiosTraidos[0].quitado_por, YO),
  },
  {
    nombre: 'eliminarCambiosAjenos', antes: { tareas: [mia()], cambiosTraidos: [prestamo({ archivos_tocados: ['Assets/a.cs'] })] },
    accion: (get) => get().eliminarCambiosAjenos('CT-1'),
    comando: 'eliminar_cambios_ajenos', args: { prestamoId: 'CT-1' },
    responde: prestamo(), lecturas: { listar_cambios_prestados: [prestamo()], listar_tareas: [mia()] },
    bien: (get) => assert.deepEqual(get().cambiosTraidos[0].archivos_tocados, []),
  },
  {
    nombre: 'crearRamaDesdeEspera',
    antes: { tareas: [mia({ estado: 'en producción' }), tarea('T-1-1', { tarea_padre_id: 'T-1', tipo: 'Sin definir', estado: 'en producción' })] },
    accion: (get) => get().crearRamaDesdeEspera('T-1-1', { titulo: 'Hija', detalles: '', tipo: 'Scripting' }),
    comando: 'crear_rama_desde_espera', args: { esperaId: 'T-1-1', titulo: 'Hija', detalles: '', tipo: 'Scripting' },
    responde: tarea('T-1-1', { titulo: 'Hija', tarea_padre_id: 'T-1', estado: 'en producción', rama_asociada: `${RAMA}/T-1-1-hija` }),
    lecturas: { listar_tareas: [mia({ estado: 'en producción' }), tarea('T-1-1', { titulo: 'Hija', tarea_padre_id: 'T-1', estado: 'en producción', rama_asociada: `${RAMA}/T-1-1-hija` })] },
    bien: (get) => { assert.equal(la(get, 'T-1-1').rama_asociada, `${RAMA}/T-1-1-hija`); assert.match(get().toast.msg, /T-1-1-hija/); },
  },
];

// ── Tauri simulado ──
const LECTURAS = /^(listar_|obtener_|cambios_pendientes$|cambios_guardados$)/;
let llamadas = [], pendiente = null, lecturas = {};
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: (comando, args) => {
    if (LECTURAS.test(comando)) {
      if (comando in lecturas) return Promise.resolve(structuredClone(lecturas[comando]));
      return Promise.resolve(comando === 'cambios_pendientes' ? { rama_actual: '/main/dev', en_rama_esperada: true, archivos: [] } : []);
    }
    llamadas.push({ comando, args });
    return new Promise((resolver, rechazar) => { pendiente = { resolver, rechazar }; });
  },
} });
const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find((c) => c.type === 'chunk' && c.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
const respirar = () => new Promise((r) => setTimeout(r, 15));

// ── Firmas reales de los comandos ──
const carpeta = '../backend/src/comandos/';
const rust = readdirSync(carpeta).filter((f) => f.endsWith('.rs')).map((f) => readFileSync(carpeta + f, 'utf8')).join('\n');
const registrados = readFileSync('../backend/src/lib.rs', 'utf8');
function comprobarFirma(comando, args) {
  const firma = new RegExp(`#\\[tauri::command\\]\\s*(?:#\\[[^\\]]*\\]\\s*)*pub (?:async )?fn ${comando}\\(([\\s\\S]*?)\\) ->`).exec(rust);
  assert.ok(firma, `${comando}: no existe como comando de Tauri`);
  assert.match(registrados, new RegExp(`\\b${comando}\\b`), `${comando}: no está registrado en lib.rs`);
  const parametros = [...firma[1].matchAll(/(\w+):\s*([^\n]+?),?\s*(?:\n|$|(?=\w+:))/g)]
    .filter(([, , tipo]) => !/State<|AppHandle|Window/.test(tipo))
    .map(([, nombre, tipo]) => ({ nombre: nombre.replace(/_(\w)/g, (_, l) => l.toUpperCase()), opcional: tipo.startsWith('Option<') }));
  for (const p of parametros) if (!p.opcional) assert.ok(p.nombre in args, `${comando}: falta ${p.nombre}`);
  for (const a of Object.keys(args)) assert.ok(parametros.some((p) => p.nombre === a), `${comando}: ${a} no es un argumento`);
}

const FOTO = ['tareas', 'sprints', 'commits', 'cambiosTraidos', 'edicionesPendientes', 'ramaWorkspace'];
const foto = () => structuredClone(Object.fromEntries(FOTO.map((k) => [k, get()[k]])));
function preparar(caso) {
  llamadas = [];
  pendiente = null;
  lecturas = {};
  useStore.setState({
    proyectoActual: 'Prueba', proyectoLocal: null, currentEmail: YO, toast: null, ramaWorkspace: null,
    usuarios: [
      { email: YO, nombre: 'Admin', apellido: 'Uno', rol: 'Administrador', fecha_alta: '2026-12-30' },
      { email: OTRA, nombre: 'Dev', apellido: 'Dos', rol: 'Desarrollador', fecha_alta: '2026-12-30' },
    ],
    tareas: [], sprints: [], commits: [], cambiosTraidos: [], edicionesPendientes: [], ...structuredClone(caso.antes ?? {}),
  });
}

for (const caso of casos) {
  const { nombre } = caso;
  try {
    for (const falla of [true, false]) {
      preparar(caso);
      const antes = foto();
      const resultado = caso.accion(get);
      await respirar();
      assert.deepEqual(llamadas, [{ comando: caso.comando, args: caso.args }], 'una sola llamada, con sus argumentos');
      comprobarFirma(caso.comando, caso.args);
      assert.deepEqual(foto(), antes, 'nada cambia antes de que el backend confirme');
      assert.notEqual(get().toast?.tone, 'ok', 'sin aviso de éxito antes de tiempo');
      if (falla) {
        pendiente.rechazar({ codigo: 'validacion', mensaje: 'No se pudo' });
        const devuelto = await resultado;
        await respirar();
        assert.ok(!devuelto, 'no dice que salió bien');
        assert.deepEqual(foto(), antes, 'si falla, la pantalla queda como estaba');
        assert.deepEqual([get().toast?.msg, get().toast?.tone], ['No se pudo', 'danger']);
      } else {
        lecturas = caso.lecturas ?? {};
        pendiente.resolver(structuredClone(caso.responde));
        await resultado;
        await respirar();
        caso.bien(get);
        assert.equal(llamadas.length, 1, 'sin llamadas dobles');
        if (!caso.silencioso) assert.ok(get().toast && get().toast.tone !== 'danger', 'avisa que se hizo');
      }
    }
  } catch (e) {
    e.message = `${nombre}: ${e.message}`;
    throw e;
  }
}

// Una respuesta que llega después de cambiar de proyecto no se mezcla con el nuevo.
preparar({ antes: { tareas: [tarea('T-1')] } });
get().asignarTarea('T-1', OTRA);
await respirar();
useStore.setState({ proyectoActual: 'Otro', revisionEquipo: get().revisionEquipo + 1 });
pendiente.resolver([mia({ asignado_a: OTRA })]);
await respirar();
assert.equal(la(get, 'T-1').asignado_a, null);
assert.equal(get().toast, null);

// Los cambios prestados llegan con las tareas.
preparar({ antes: { tareas: [] } });
lecturas = { listar_tareas: [mia()], listar_cambios_prestados: [prestamo()] };
await get().cargarTareas();
assert.equal(get().cambiosTraidos.length, 1);

console.log(`OK: ${casos.length} acciones llaman a su comando con los argumentos de Rust, esperan la respuesta y no dejan cambios falsos si falla.`);
