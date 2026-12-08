import assert from 'node:assert/strict';
import { build } from 'vite';

const llamadas = [];
let respuesta = [];
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async (comando, args) => {
    llamadas.push({ comando, args });
    if (comando === 'eliminar_tarea') {
      if (respuesta instanceof Error) throw respuesta;
      return respuesta;
    }
    return [];
  },
} });
const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find(c => c.type === 'chunk' && c.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
const tarea = { id: 'T-1', titulo: 'Propia pendiente', creado_por: 'autor@example.test', estado: 'por hacer', eliminada: false, pendiente_aprobacion: true, tarea_padre_id: null };
const edicion = { id: 'EP-1', tarea_id: tarea.id };
function preparar(rol, email = 'autor@example.test') {
  const usuario = { email, nombre: 'Prueba', apellido: '', rol, fecha_alta: '2026-12-07' };
  useStore.setState({ proyectoActual: 'Prueba', currentEmail: email, usuarios: [usuario], tareas: [{ ...tarea }], edicionesPendientes: [edicion] });
  llamadas.length = 0;
}
for (const rol of ['Desarrollador', 'Tester', 'Colaborador externo']) {
  preparar(rol, 'ajeno@example.test');
  assert.equal(await get().eliminarTarea(tarea.id, ''), false);
  assert.equal(llamadas.length, 0, 'no envía una eliminación ajena');
  preparar(rol);
  respuesta = new Error('No se pudo guardar');
  assert.equal(await get().eliminarTarea(tarea.id, ''), false);
  assert.equal(get().tareas[0].eliminada, false);
  assert.equal(get().edicionesPendientes.length, 1, 'el error conserva aprobación/edición');
  respuesta = [{ ...tarea, eliminada: true, pendiente_aprobacion: false }];
  assert.equal(await get().eliminarTarea(tarea.id, ''), true);
  assert.deepEqual(llamadas.at(-1), { comando: 'eliminar_tarea', args: { id: tarea.id, justificacion: '' } });
  assert.equal(get().tareas.filter(t => t.pendiente_aprobacion && !t.eliminada).length, 0);
  assert.deepEqual(get().edicionesPendientes, []);
}
for (const rol of ['Líder', 'Administrador']) {
  preparar(rol, 'gestor@example.test');
  useStore.setState({ tareas: [{ ...tarea, estado: 'en revisión' }] });
  respuesta = [{ ...tarea, estado: 'en revisión', eliminada: true, pendiente_aprobacion: false }];
  assert.equal(await get().eliminarTarea(tarea.id, ''), true, 'gestor puede eliminar ajenas en revisión');
  assert.equal(get().tareas.filter(t => t.estado === 'en revisión' && !t.eliminada).length, 0);
}
preparar('Desarrollador');
useStore.setState({ tareas: [{ ...tarea }, { ...tarea, id: 'T-1-1', tarea_padre_id: tarea.id, creado_por: 'otra@example.test' }] });
assert.equal(await get().eliminarTarea(tarea.id, ''), false, 'no arrastra subtareas ajenas');
assert.equal(llamadas.length, 0);
preparar('Administrador');
let completar;
respuesta = new Promise(r => { completar = r; });
const anterior = get().eliminarTarea(tarea.id, '');
useStore.setState({ proyectoActual: 'Otro', revisionEquipo: get().revisionEquipo + 1 });
completar([{ ...tarea, eliminada: true }]);
assert.equal(await anterior, false);
assert.equal(get().tareas[0].eliminada, false, 'una respuesta tardía no contamina otro proyecto');
console.log('OK: autoría, todos los roles, rechazo sin IPC, errores, revisión/aprobación, subtareas ajenas y respuesta tardía.');
