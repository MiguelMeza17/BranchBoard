import assert from 'node:assert/strict';
import { build } from 'vite';

// Cambiar de rama con cambios sin enviar: abre la ventana en vez de un aviso, y al resolverlo sigue.
const A = '/main/dev/T-1-a', B = '/main/dev/T-2-b';
const llamadas = [];
let limpia = false, falloLlevar = null, rama = A, guardado = null, falloRecuperar = null;
const sinEnviar = { codigo: 'cambios_sin_enviar', mensaje: 'Tienes 1 cambio(s) sin enviar' };
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async (comando, args) => {
    llamadas.push({ comando, args });
    if (comando === 'cambios_pendientes') return { rama_actual: rama, en_rama_esperada: true, archivos: limpia ? [] : ['a.cs'] };
    if (comando === 'abrir_en_unity') {
      if (rama !== args.rama && !limpia) throw sinEnviar;
      rama = args.rama;
      return { rama_actual: rama, changeset: null, ejecutable: 'Unity.exe', usa_hub: false };
    }
    if (comando === 'llevar_cambios_a_tarea') { if (falloLlevar) throw falloLlevar; rama = B; return B; }
    if (comando === 'tomar_tarea') {
      if (!limpia && !args.llevarCambios) throw sinEnviar;
      rama = '/main/dev/T-3-c';
      return [{ ...get().tareas.find((t) => t.id === 'T-3'), rama_asociada: rama }];
    }
    if (comando === 'guardar_cambios') { limpia = true; guardado = { shelve: 7, tarea_id: args.tareaId, fecha: '2026-12-24T21:00:00', archivos: ['a.cs'] }; return guardado; }
    if (comando === 'recuperar_cambios') { if (!limpia) throw sinEnviar; if (falloRecuperar) throw falloRecuperar; limpia = false; guardado = null; return A; }
    if (comando === 'cambios_guardados') return guardado ? [guardado] : [];
    return [];
  },
} });
const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find((c) => c.type === 'chunk' && c.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
const espera = async (cond) => { for (let i = 0; i < 100 && !cond(); i++) await new Promise((r) => setTimeout(r, 10)); assert.ok(cond(), String(cond)); };
const base = get().tareas.find((t) => !t.tarea_padre_id && t.estado === 'por hacer');
const tarea = (id, r) => ({ ...base, id, titulo: id, rama_asociada: r, asignado_a: null, eliminada: false, pendiente_aprobacion: false });
useStore.setState({ proyectoActual: 'Prueba', proyectoLocal: null, tareas: [tarea('T-1', A), tarea('T-2', B), tarea('T-3', null)], commits: [], toast: null });
const cuantas = (c) => llamadas.filter((l) => l.comando === c).length;

get().abrirEnUnity('T-2', B);
await espera(() => get().cambioDeRama);
assert.deepEqual({ ...get().cambioDeRama }, { tareaId: 'T-2', rama: B, hash: undefined });
assert.equal(get().toast, null, 'sin aviso rojo');
assert.equal(get().cambiosSinCheckin[A], 1);

falloLlevar = { codigo: 'validacion', mensaje: 'a.cs es distinto en la otra rama' };
await assert.rejects(get().seguirCambioDeRama(true), /distinto/);
assert.ok(get().cambioDeRama, 'si falla, la ventana sigue abierta');
assert.equal(cuantas('abrir_en_unity'), 1, 'si falla no abre Unity');

falloLlevar = null;
await get().seguirCambioDeRama(true);
await espera(() => cuantas('abrir_en_unity') === 2 && get().ramaWorkspace === B);
assert.equal(get().cambioDeRama, null);

const email = get().currentEmail;
get().tomarTarea('T-3', email);
await espera(() => get().cambioDeRama?.tareaId === 'T-3');
await get().seguirCambioDeRama(true);
assert.equal(llamadas.filter((l) => l.comando === 'tomar_tarea').at(-1).args.llevarCambios, true);
assert.equal(get().tareas.find((t) => t.id === 'T-3').rama_asociada, '/main/dev/T-3-c');

// Ya enviados o descartados: sigue sin llevar nada.
get().abrirEnUnity('T-1', A);
await espera(() => get().cambioDeRama);
limpia = true;
await get().seguirCambioDeRama(false);
await espera(() => rama === A);
assert.equal(cuantas('llevar_cambios_a_tarea'), 2);

// Guardar para después: la carpeta queda limpia y el cambio sigue; al volver ofrece recuperarlos.
limpia = false;
get().abrirEnUnity('T-2', B);
await espera(() => get().cambioDeRama);
await get().guardarCambios('T-1');
assert.equal(get().guardados.length, 1);
await get().seguirCambioDeRama(false);
await espera(() => rama === B);
let abiertas = cuantas('abrir_en_unity');
get().abrirEnUnity('T-1', A);
assert.deepEqual({ ...get().ofrecerGuardados }, { tareaId: 'T-1', rama: A });
assert.equal(cuantas('abrir_en_unity'), abiertas, 'primero pregunta');

falloRecuperar = { codigo: 'validacion', mensaje: 'a.cs cambió' };
await assert.rejects(get().recuperarGuardados(get().guardados[0]), /cambió/);
await espera(() => get().guardados.length === 1);
falloRecuperar = null;
limpia = false;
assert.equal(await get().recuperarGuardados(get().guardados[0]), false, 'con otros cambios abre su ventana');
await espera(() => get().cambioDeRama);
get().cerrarCambioDeRama();
limpia = true;
assert.equal(await get().recuperarGuardados(get().guardados[0]), true);
assert.equal(get().guardados.length, 0);
rama = A;
get().abrirEnUnity('T-1', A, undefined, true);
await espera(() => cuantas('abrir_en_unity') === abiertas + 1);
console.log('OK: ventana en vez de aviso, llevar, tomar llevando, seguir con la carpeta limpia, guardar y recuperar.');
