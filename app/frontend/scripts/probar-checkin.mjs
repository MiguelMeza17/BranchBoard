import assert from 'node:assert/strict';
import { build } from 'vite';

const rama = '/main/dev/T-105-prueba';
const campos = { titulo: '  Ajustar lluvia  ', descripcion: '  Sin cambiar la escena  ', tipo: 'Scripting' };
const commit = { id: 'C-212', tarea_id: 'T-105', hash: '212', mensaje: 'Ajustar lluvia', tipo: 'Scripting', autor: 'dev@example.test', fecha: '2026-12-07T20:00:00' };
const llamadas = [];
let respuesta;
let confirmados = [];
let pendientes = ['Assets/Lluvia.cs', 'Assets/Lluvia.cs.meta'];
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async (comando, args) => {
    llamadas.push({ comando, args });
    if (comando === 'hacer_checkin') {
      if (respuesta instanceof Error) throw respuesta;
      return respuesta;
    }
    if (comando === 'listar_commits') return confirmados;
    if (comando === 'cambios_pendientes') return { rama_actual: rama, en_rama_esperada: true, archivos: pendientes };
    return [];
  },
} });
const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find(c => c.type === 'chunk' && c.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
useStore.setState({ proyectoActual: 'Prueba', proyectoLocal: null, currentEmail: 'dev@example.test', commits: [], cambiosSinCheckin: { [rama]: 2 } });
await assert.rejects(get().hacerCheckin(rama, { ...campos, titulo: '  ' }));
assert.equal(llamadas.filter(l => l.comando === 'hacer_checkin').length, 0);

respuesta = new Error('El workspace está en otra rama');
await assert.rejects(get().hacerCheckin(rama, campos), /otra rama/);
assert.deepEqual(get().commits, [], 'un error no crea un commit simulado');
assert.equal(get().cambiosSinCheckin[rama], 2, 'un error conserva los pendientes');
assert.equal(get().checkinEnCurso, false);

let completar;
respuesta = new Promise(r => { completar = r; });
const guardando = get().hacerCheckin(rama, campos);
assert.equal(get().checkinEnCurso, true);
assert.deepEqual(get().commits, [], 'espera al backend antes de mostrar éxito');
await assert.rejects(get().hacerCheckin(rama, campos), /en curso/);
assert.equal(llamadas.filter(l => l.comando === 'hacer_checkin').length, 2, 'solo un envío nuevo; el anterior fue el fallo probado');
assert.deepEqual(llamadas.filter(l => l.comando === 'hacer_checkin').at(-1).args,
  { rama, titulo: 'Ajustar lluvia', descripcion: 'Sin cambiar la escena', tipo: 'Scripting' });
confirmados = [commit]; pendientes = [];
completar(commit);
assert.equal((await guardando).hash, '212');
assert.equal(get().checkinEnCurso, false);
assert.deepEqual(get().commits.map(c => c.hash), ['212'], 'usa el changeset que devolvió el backend');
assert.equal(get().cambiosSinCheckin[rama], 0);

let terminarAnterior;
respuesta = new Promise(r => { terminarAnterior = r; });
const anterior = get().hacerCheckin(rama, campos);
useStore.setState({ proyectoActual: 'Otro', revisionEquipo: get().revisionEquipo + 1, commits: [{ ...commit, id: 'otro', hash: '300' }] });
terminarAnterior(commit);
await anterior;
assert.deepEqual(get().commits.map(c => c.hash), ['300'], 'una respuesta tardía no modifica otro proyecto');
assert.equal(get().checkinEnCurso, false);
console.log('OK: IPC real controlado, comentario, errores sin commits ficticios, confirmación, bloqueo doble envío, refresco y cambio de proyecto.');
