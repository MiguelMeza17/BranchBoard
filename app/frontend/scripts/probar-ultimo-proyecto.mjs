import assert from 'node:assert/strict';
import { build } from 'vite';

const memoria = new Map();
globalThis.localStorage = {
  getItem: k => memoria.get(k) ?? null,
  setItem: (k, v) => memoria.set(k, v),
  removeItem: k => memoria.delete(k),
};
const cuenta = { correo: 'ana@example.test', nombre: 'Ana', apellido: '' };
const entrada = { estado: 'dentro', email: cuenta.correo, rol: 'Tester', rol_verificado: true, proyecto: 'Nombre actual', configurado_ahora: false };
const llamadas = [];
let respuesta = entrada;
let workspaces = [];
let sesion = { activa: false, email: null };
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {
  invoke: async (comando, args) => {
    llamadas.push({ comando, args });
    if (['abrir_proyecto_local', 'abrir_proyecto_servidor', 'entrar_a_proyecto', 'crear_proyecto_servidor'].includes(comando)) {
      if (respuesta instanceof Error) throw respuesta;
      return respuesta;
    }
    if (comando === 'crear_proyecto_local') return { ruta: 'D:\\Proyecto nuevo', entrada };
    if (comando === 'proyecto_en_el_servidor') return 'uuid-estable';
    if (comando === 'listar_workspaces_locales') return workspaces;
    if (comando === 'sesion_unity_vc') return sesion;
    return [];
  },
} });

async function cargar(entry, vuelta = '') {
  const resultado = await build({ configFile: false, logLevel: 'silent', build: {
    write: false, minify: false, lib: { entry, formats: ['es'] },
  } });
  const codigo = (Array.isArray(resultado) ? resultado[0] : resultado).output.find(x => x.type === 'chunk' && x.isEntry).code;
  return import(`data:text/javascript;base64,${Buffer.from(codigo + '\n//' + vuelta).toString('base64')}`);
}
const persistencia = await cargar('src/lib/ultimoProyecto.ts');
const { api } = await cargar('src/lib/api.ts');
let { useStore } = await cargar('src/store/useStore.ts', 'primera apertura');
let get = () => useStore.getState();
const sinMockup = () => { throw new Error('No debe usar datos de ejemplo'); };
const esperar = async () => {
  for (let i = 0; i < 100 && get().restaurandoProyecto; i++) await new Promise(setImmediate);
  assert.equal(get().restaurandoProyecto, false, 'la reapertura termina');
  await new Promise(setImmediate);
};
get().entrarSinProyecto(cuenta);
assert.equal(get().proyectoActual, '', 'primera entrada sin referencia');
const abierto = await api.abrirProyectoLocal('D:\\Mi proyecto', sinMockup);
get().entrarAProyecto(abierto.proyecto, abierto.proyecto, 'D:\\Mi proyecto', abierto.destino);
assert.deepEqual(persistencia.leerUltimoProyecto(cuenta.correo), { tipo: 'local', ruta: 'D:\\Mi proyecto' });
assert.deepEqual(persistencia.leerUltimoProyecto(' ANA@example.test '), { tipo: 'local', ruta: 'D:\\Mi proyecto' });
assert.ok([...memoria.values()].every(v => !v.includes('Tester')), 'no se guardan roles');

// Otra instancia del store (como reiniciar la app), con el mismo almacenamiento.
({ useStore } = await cargar('src/store/useStore.ts', 'reinicio'));
get().entrarSinProyecto(cuenta);
assert.equal(get().restaurandoProyecto, true);
await esperar();
assert.equal(get().proyectoActual, entrada.proyecto);
assert.equal(get().usuarios[0].rol, 'Tester', 'el rol se vuelve a leer, no se persiste');
assert.ok(llamadas.some(c => c.comando === 'abrir_proyecto_local' && c.args.carpeta === 'D:\\Mi proyecto'));

const base = useStore.getInitialState();
const reset = () => { useStore.setState({ ...base, revisionEquipo: get().revisionEquipo + 1 }, true); llamadas.length = 0; };
reset();
get().entrarSinProyecto({ ...cuenta, correo: 'otra@example.test' });
await esperar();
assert.equal(get().proyectoActual, '', 'otra cuenta no abre el proyecto de Ana');
assert.equal(llamadas.length, 0);

for (const destino of [{ tipo: 'servidor', id: 'uuid-estable' }, { tipo: 'unity', ruta: 'D:\\Unity Proyecto' }]) {
  reset();
  persistencia.guardarUltimoProyecto(cuenta.correo, destino);
  workspaces = [{ nombre: 'Workspace', ruta: 'd:/Unity Proyecto/', tiene_db_branchboard: true }];
  get().entrarSinProyecto(cuenta);
  await esperar();
  assert.equal(get().proyectoActual, entrada.proyecto);
  assert.ok(llamadas.some(c => c.comando === (destino.tipo === 'unity' ? 'entrar_a_proyecto' : 'abrir_proyecto_servidor')));
}
reset();
workspaces = [];
get().entrarSinProyecto(cuenta);
await esperar();
assert.equal(get().proyectoActual, '');
assert.ok(!llamadas.some(c => c.comando === 'entrar_a_proyecto'), 'no inicializa un workspace ausente');

for (const fallo of [new Error('Sin conexión'), { estado: 'no_registrado', email: cuenta.correo, proyecto: 'Revocado' }]) {
  reset();
  persistencia.guardarUltimoProyecto(cuenta.correo, { tipo: 'servidor', id: 'uuid-estable' });
  respuesta = fallo;
  get().entrarSinProyecto(cuenta);
  await esperar();
  assert.equal(get().proyectoActual, '');
  assert.equal(get().accesoCompletado, true, 'permite elegir otro proyecto');
  assert.match(get().toast.msg, /No se pudo reabrir/);
  assert.deepEqual(persistencia.leerUltimoProyecto(cuenta.correo), { tipo: 'servidor', id: 'uuid-estable' });
}
respuesta = entrada;

const antesDeFallo = persistencia.leerUltimoProyecto(cuenta.correo);
respuesta = { estado: 'pendiente', email: cuenta.correo, proyecto: 'Otro' };
assert.equal((await api.abrirProyectoServidor('otro-id', sinMockup)).destino, undefined);
assert.deepEqual(persistencia.leerUltimoProyecto(cuenta.correo), antesDeFallo, 'una apertura denegada no reemplaza la anterior');
respuesta = entrada;

// La creación también produce una referencia estable.
assert.deepEqual((await api.crearProyectoServidor('Nuevo', sinMockup)).destino, { tipo: 'servidor', id: 'uuid-estable' });
assert.deepEqual((await api.crearProyectoLocal({}, sinMockup)).entrada.destino, { tipo: 'local', ruta: 'D:\\Proyecto nuevo' });

// Una respuesta tardía no devuelve a la cuenta anterior después de cerrar sesión.
reset();
let completar;
respuesta = new Promise(resolve => { completar = resolve; });
get().entrarSinProyecto(cuenta);
get().cerrarSesionBranchBoard();
completar(entrada);
await new Promise(setImmediate);
assert.equal(get().cuentaBranchBoard, null);
assert.equal(get().proyectoActual, '');
assert.equal(get().restaurandoProyecto, false);
respuesta = entrada;

// El sondeo de Unity del arranque no pisa una cuenta/proyecto sin Unity.
reset();
get().entrarSinProyecto(cuenta);
await esperar();
await get().cargarSesionUnityVc();
assert.equal(get().accesoCompletado, true);
sesion = { activa: true, email: 'otra-unity@example.test' };
await get().cargarSesionUnityVc();
assert.equal(get().currentEmail, cuenta.correo);

// Datos dañados y almacenamiento no disponible no impiden entrar.
reset();
memoria.set(`branchboard.ultimoProyecto.v1:${cuenta.correo}`, '{mal');
get().entrarSinProyecto(cuenta);
assert.equal(get().restaurandoProyecto, false);
assert.equal(get().proyectoActual, '');
globalThis.localStorage = { getItem: () => { throw new Error('Deshabilitado'); }, setItem: () => { throw new Error('Lleno'); } };
assert.equal(persistencia.leerUltimoProyecto(cuenta.correo), null);
assert.doesNotThrow(() => persistencia.guardarUltimoProyecto(cuenta.correo, { tipo: 'local', ruta: 'D:\\P' }));
console.log('OK: reinicio, cuentas aisladas, local/servidor/Unity, creación, acceso revocado, fallos, respuestas tardías y sondeo Unity.');
