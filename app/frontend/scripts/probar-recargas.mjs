import assert from 'node:assert/strict';
import { build } from 'vite';

// Recargas sin cambios (el servidor revisa cada 5 s): el store no debe avisar a las pantallas ni
// cambiar los arreglos si lo que llegó del backend es igual a lo que ya había.
async function cargar(entry, plugins = []) {
  const resultado = await build({
    configFile: false,
    logLevel: 'silent',
    plugins,
    build: { write: false, minify: false, lib: { entry, formats: ['es'] } },
  });
  const salida = Array.isArray(resultado) ? resultado[0] : resultado;
  const codigo = salida.output.find((item) => item.type === 'chunk' && item.isEntry).code;
  return import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
}

globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {} });
globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.__apiRecargas = {};
const store = await cargar('src/store/useStore.ts', [{
  name: 'backend-controlado-para-recargas',
  enforce: 'pre',
  resolveId(source) { if (source === '../lib/api') return '\0api-recargas'; },
  load(id) {
    if (id !== '\0api-recargas') return;
    return `export const enTauri = () => true;
      export class ErrorBackend extends Error {}
      export const mensajeDeError = e => String(e);
      export const api = new Proxy({}, { get: (_, key) => globalThis.__apiRecargas[key] });`;
  },
}]);

// Como el backend real: cada respuesta es un arreglo nuevo (JSON deserializado), aunque sea igual.
let servidor = Array.from({ length: 300 }, (_, i) => ({
  id: `T-${i}`, titulo: `Tarea ${i}`, estado: 'por hacer', tipo: 'Scripting', tarea_padre_id: null, asignado_a: null,
}));
const copia = (x) => JSON.parse(JSON.stringify(x));
Object.assign(__apiRecargas, {
  listarTareas: async () => copia(servidor),
  listarEdicionesPendientes: async () => [],
  listarCommits: async () => [],
  listarSprints: async () => [],
  listarDocumentos: async () => [],
});

const { useStore } = store;
const get = useStore.getState;
await get().cargarTareas();
const primeras = get().tareas;
assert.equal(primeras.length, 300);

let avisosTareas = 0;
useStore.subscribe((s, previo) => { if (s.tareas !== previo.tareas) avisosTareas++; });
const inicio = performance.now();
for (let i = 0; i < 20; i++) {
  await get().cargarTareas();
  await get().cargarCommits();
  await get().cargarSprints();
  await get().cargarDocumentos();
}
const ms = performance.now() - inicio;
assert.equal(avisosTareas, 0, 'sin cambios no se reemplaza `tareas`');
assert.equal(get().tareas, primeras);
assert.equal(get().cargasEnCurso, 0, 'el contador de lecturas vuelve a 0');

// Un cambio real: solo esa tarea es un objeto nuevo; las demás conservan el suyo (TaskCard no se repinta).
servidor = copia(servidor);
servidor[5].estado = 'en producción';
await get().cargarTareas();
assert.equal(avisosTareas, 1);
assert.notEqual(get().tareas, primeras);
assert.equal(get().tareas[5].estado, 'en producción');
assert.notEqual(get().tareas[5], primeras[5]);
assert.equal(get().tareas.filter((t, i) => t === primeras[i]).length, 299);

console.log(`Recargas: 20 rondas sin cambios con 300 tareas, 0 avisos a las pantallas (${ms.toFixed(0)} ms en total).`);
