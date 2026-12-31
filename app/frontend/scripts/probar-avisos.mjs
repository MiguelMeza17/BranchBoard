// Destino de los avisos de Windows (#334) y "Eliminar todo" de la Papelera (#333).
import assert from 'node:assert/strict';
import { build } from 'vite';

const llamadas = [];
let respuesta;
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async (comando, args) => {
    llamadas.push({ comando, args });
    if (comando === 'vaciar_papelera') {
      if (respuesta instanceof Error) throw respuesta;
      return respuesta;
    }
    return [];
  },
} });
async function cargar(entry) {
  const bundle = await build({ configFile: false, logLevel: 'silent', build: {
    write: false, minify: false, lib: { entry, formats: ['es'] },
  } });
  const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find((c) => c.type === 'chunk' && c.isEntry).code;
  return import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
}

const { rutaDeAviso, rutaDeNotificacion } = await cargar('src/lib/avisos.ts');
const tareas = [{ id: 'T-1', eliminada: false }, { id: 'T-2', eliminada: true }];
for (const [destino, esperado] of [
  [null, null],
  ['inicio', { a: '/scrum' }],
  ['usuarios', { a: '/usuarios' }],
  ['avance', { a: '/avance' }],
  ['chat/grupo', { a: '/chat' }],
  ['chat/ana@example.test', { a: '/chat/ana%40example.test' }],
  ['tarea/T-1', { a: '/scrum', state: { focusTareaId: 'T-1' } }],
  ['tarea/T-2', { a: '/papelera' }],
  ['tarea/T-9', { a: '/scrum' }],
]) assert.deepEqual(rutaDeAviso(destino, tareas), esperado, String(destino));

// Clic en la campana: manda el estado actual de la tarea.
const T = (id, mas) => ({ id, eliminada: false, estado: 'en producción', ...mas });
const actuales = [T('A'), T('P', { pendiente_aprobacion: true }), T('E', { edicion_pendiente: true }), T('R', { estado: 'en revisión' }), T('X', { eliminada: true })];
const foco = (a, id) => ({ a, state: { focusTareaId: id } });
for (const [tipo, tarea_id, esperado] of [
  ['tarea_asignada', 'A', foco('/scrum', 'A')],
  ['inactividad', 'A', foco('/scrum', 'A')],
  ['aprobacion_tarea', 'P', foco('/pendientes', 'P')],
  ['aprobacion_tarea', 'A', foco('/scrum', 'A')],
  ['edicion_pendiente', 'E', foco('/pendientes', 'E')],
  ['edicion_pendiente', 'A', foco('/scrum', 'A')],
  ['tarea_a_revision', 'R', foco('/revision', 'R')],
  ['revision_asignada', 'R', foco('/revision', 'R')],
  ['tarea_a_revision', 'A', foco('/scrum', 'A')],
  ['mensaje', 'R', foco('/scrum', 'R')],
  ['tarea_eliminada', 'X', { a: '/papelera' }],
  ['tarea_asignada', 'NO', null],
  ['accion_bd', null, { a: '/ajustes' }],
  ['mensaje', null, { a: '/chat' }],
]) assert.deepEqual(rutaDeNotificacion({ tipo, tarea_id }, actuales), esperado, `${tipo} ${tarea_id}`);

const { puedeEliminarDefinitivo } = await cargar('src/lib/permisos.ts');
const dev = { email: 'dev@example.test', rol: 'Desarrollador' };
const papelera = [
  { id: 'A', creado_por: dev.email, tarea_padre_id: null, eliminada: true },
  { id: 'B', creado_por: dev.email, tarea_padre_id: null, eliminada: true },
  { id: 'B-1', creado_por: 'otra@example.test', tarea_padre_id: 'B', eliminada: true },
];
assert.deepEqual(papelera.map((t) => puedeEliminarDefinitivo(dev, t, papelera)), [true, false, false]);
assert.ok(papelera.every((t) => puedeEliminarDefinitivo({ ...dev, rol: 'Líder' }, t, papelera)));

const { useStore } = await cargar('src/store/useStore.ts');
useStore.setState({ proyectoActual: 'Prueba', currentEmail: dev.email, usuarios: [{ ...dev, nombre: 'Dev', apellido: '', fecha_alta: '' }], tareas: papelera });
respuesta = { tareas: [papelera[0]], ramas_sin_borrar: ['/main/A'] };
await useStore.getState().vaciarPapelera();
assert.equal(llamadas.filter((l) => l.comando === 'vaciar_papelera').length, 1);
assert.deepEqual(useStore.getState().tareas.map((t) => t.id), ['B', 'B-1']);
assert.match(useStore.getState().toast.mensaje ?? useStore.getState().toast.msg ?? JSON.stringify(useStore.getState().toast), /1 tarea eliminada.*\/main\/A/);
console.log('Avisos y Papelera: ok');
process.exit(0);
