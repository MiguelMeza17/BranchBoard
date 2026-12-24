import assert from 'node:assert/strict';
import { build } from 'vite';

// Aviso de versión nueva: se guarda lo encontrado, un fallo de red no molesta ni borra el aviso,
// "Más tarde" lo calla solo para esa versión y al quedar al día desaparece.
const resultado = await build({
  configFile: false, logLevel: 'silent',
  plugins: [{
    name: 'api-controlada', enforce: 'pre',
    resolveId(source) { if (source === '../lib/api') return '\0api-aviso'; },
    load(id) {
      if (id !== '\0api-aviso') return;
      return `export const enTauri = () => true;
        export class ErrorBackend extends Error {}
        export const mensajeDeError = e => String(e);
        export const api = new Proxy({}, { get: (_, key) => globalThis.__api[key] });`;
    },
  }],
  build: { write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] } },
});
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {} });
globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.__api = {};
const salida = Array.isArray(resultado) ? resultado[0] : resultado;
const codigo = salida.output.find((x) => x.type === 'chunk' && x.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
const responde = (version_nueva) => { globalThis.__api.buscarActualizacion = async () => ({ version_actual: '0.2.0', version_nueva, notas: null }); };
const seVe = () => !!get().actualizacion && get().actualizacion.version_nueva !== get().versionPospuesta;

responde(null); await get().revisarVersionNueva(); assert.equal(seVe(), false, 'al día no avisa');
responde('0.2.1'); await get().revisarVersionNueva(); assert.equal(seVe(), true, 'avisa sin pulsar nada');
globalThis.__api.buscarActualizacion = async () => { throw new Error('sin red'); };
await get().revisarVersionNueva(); assert.equal(seVe(), true, 'un fallo de red conserva el aviso');
assert.equal(get().toast, null, 'un fallo de red no muestra errores');
get().posponerVersionNueva(); assert.equal(seVe(), false, 'Más tarde lo oculta');
responde('0.2.1'); await get().revisarVersionNueva(); assert.equal(seVe(), false, 'no insiste con la misma versión');
responde('0.2.2'); await get().revisarVersionNueva(); assert.equal(seVe(), true, 'otra versión vuelve a avisar');
responde(null); await get().revisarVersionNueva(); assert.equal(seVe(), false);
console.log('OK: aviso de versión nueva, sin red, Más tarde y versión siguiente.');
