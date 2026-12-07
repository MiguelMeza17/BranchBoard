import assert from 'node:assert/strict';
import { build } from 'vite';

const rama = '/main/dev/CorreccionesEtapasBasicas1-6';
let respuesta = { rama_actual: rama, en_rama_esperada: true, archivos: Array.from({ length: 16 }, (_, i) => `Assets/archivo ${i}.cs`) };
let reportes = [];
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async comando => {
    if (comando === 'cambios_pendientes') {
      if (respuesta instanceof Error) throw respuesta;
      return respuesta;
    }
    if (comando === 'listar_actividad_pendiente') return reportes;
    return [];
  },
} });
const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find(c => c.type === 'chunk' && c.isEntry).code;
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
useStore.setState({ proyectoActual: 'VirusTF', proyectoLocal: null, currentEmail: 'dev@example.test', cambiosSinCheckin: {} });
await get().refrescarRamaWorkspace();
assert.deepEqual(get().cambiosSinCheckin, { [rama]: 16 }, 'muestra todos los archivos que devuelve cm');
assert.equal(get().ramaWorkspace, rama);
assert.equal(get().archivosPendientes[rama].length, 16, 'conserva las rutas para la lista, no solo el contador');
const remoto = { usuario: 'bea@example.test', origen: 'b'.repeat(32), rama,
  archivos: [{ ruta: 'Assets/Materiales/Luz.mat', estado: 'AD' }],
  observado_en: '2026-12-07T20:00:00.000Z', local: false };
respuesta = { ...respuesta, archivos_detallados: respuesta.archivos.map(ruta => ({ ruta, estado: 'CH' })), actividad: [remoto] };
await get().refrescarRamaWorkspace();
assert.equal(get().archivosPendientes[rama][0].estado, 'CH');
assert.deepEqual(get().actividadPendiente, [remoto], 'carga los reportes de otras personas para el mismo bloque');

respuesta = { rama_actual: rama, en_rama_esperada: true, archivos: [] };
await get().aplicarResumenPolling({ rama_actual: rama, tareas_modificadas: [], tareas_cerradas: [] });
await new Promise(setImmediate);
assert.deepEqual(get().cambiosSinCheckin, { [rama]: 0 }, 'el refresco actualiza el contador aunque no cambien las tareas');

respuesta = { rama_actual: '/main/dev/Otra', en_rama_esperada: true, archivos: ['Assets/Otro.cs'] };
await get().refrescarRamaWorkspace();
assert.deepEqual(get().cambiosSinCheckin, { '/main/dev/Otra': 1 }, 'no conserva cambios en la rama anterior');

respuesta = new Error('No se pudo leer Unity VC');
await get().refrescarRamaWorkspace();
assert.match(get().errorCambiosSinCheckin, /No se pudo leer/);
assert.equal(get().cambiosSinCheckin['/main/dev/Otra'], 1, 'un error no se convierte en cero cambios');

let completarVieja;
respuesta = new Promise(r => { completarVieja = r; });
const vieja = get().refrescarRamaWorkspace();
respuesta = { rama_actual: rama, en_rama_esperada: true, archivos: ['Assets/Nuevo.cs', 'Assets/Nuevo.cs.meta'] };
await get().refrescarRamaWorkspace();
completarVieja({ rama_actual: '/main/dev/Otra', en_rama_esperada: true, archivos: [] });
await vieja;
assert.deepEqual(get().cambiosSinCheckin, { [rama]: 2 }, 'una consulta antigua no pisa la nueva');
assert.equal(get().errorCambiosSinCheckin, null);

let completarProyectoAnterior;
respuesta = new Promise(r => { completarProyectoAnterior = r; });
const proyectoAnterior = get().refrescarRamaWorkspace();
get().entrarAProyecto('Otro proyecto', 'Otro workspace');
assert.deepEqual(get().cambiosSinCheckin, {}, 'cambiar de proyecto limpia el contador');
// La nueva carga hace su consulta independiente; completar ambas con datos del
// proyecto viejo nunca debe aplicar la primera respuesta a la nueva revisión.
respuesta = { rama_actual: '/main/dev/NuevoProyecto', en_rama_esperada: true, archivos: [] };
await get().refrescarRamaWorkspace();
completarProyectoAnterior({ rama_actual: rama, en_rama_esperada: true, archivos: Array(99).fill('viejo') });
await proyectoAnterior;
await new Promise(setImmediate);
assert.equal(get().cambiosSinCheckin[rama], undefined);
assert.equal(get().cambiosSinCheckin['/main/dev/NuevoProyecto'], 0);
assert.equal(get().archivosPendientes[rama], undefined);
useStore.setState({ proyectoLocal: '' });
reportes = [remoto];
await get().refrescarRamaWorkspace();
assert.deepEqual(get().actividadPendiente, [remoto], 'también ve reportes quien no tiene workspace local');
get().cerrarSesionBranchBoard();
assert.deepEqual(get().actividadPendiente, [], 'cerrar sesión retira las listas de la cuenta anterior');
assert.deepEqual(get().archivosPendientes, {});
console.log('OK: archivos reales del IPC, polling sin cambios de tareas, cero real, cambio de rama/proyecto, fallos y respuestas tardías.');
