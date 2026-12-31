import assert from 'node:assert/strict';
import { build } from 'vite';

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

const chat = await cargar('src/lib/chat.ts');
const [ANA, ZOE, LEO] = ['ana@x.dev', 'zoe@x.dev', 'leo@x.dev'];
const u = (email, nombre, apellido) => ({ email, nombre, apellido, rol: 'Tester', fecha_alta: '' });

// Texto: menciones guardadas y tareas que existen.
const existe = (id) => ['T-104', 'T-104-2'].includes(id);
const partes = (texto, nombres = []) =>
  chat.partesDeTexto(texto, nombres, existe).filter((p) => p.tipo !== 'texto').map((p) => `${p.tipo}:${p.texto}`);
assert.deepEqual(partes('Mira T-104, T-104-2 y T-999.'), ['tarea:T-104', 'tarea:T-104-2']);
assert.deepEqual(partes('T-104-7 no existe, AT-104 y T-1045 tampoco'), []);
assert.deepEqual(partes('(T-104) T-104-'), ['tarea:T-104', 'tarea:T-104']);
assert.deepEqual(partes('@Zoe Gil y @Zoe', ['Zoe', 'Zoe Gil']), ['mencion:@Zoe Gil', 'mencion:@Zoe']);
assert.deepEqual(partes('@Zoe Gil', []), [], 'sin mención guardada no se resalta');
assert.deepEqual(partes('@Zoey', ['Zoe']), []);
const largo = 'Hola @Zoe (T-104)\nfin';
assert.equal(chat.partesDeTexto(largo, ['Zoe'], existe).map((p) => p.texto).join(''), largo);

// Lista al escribir @.
assert.deepEqual(chat.mencionAbierta('hola @zo', 8), { inicio: 5, filtro: 'zo' });
assert.deepEqual(chat.mencionAbierta('@', 1), { inicio: 0, filtro: '' });
assert.equal(chat.mencionAbierta('correo@x', 8), null);
assert.equal(chat.mencionAbierta('@Zoe Gil ', 9), null);
const equipo = [u(ZOE, 'Zoé', 'Gil'), u(LEO, 'Leo', 'Zapata')];
assert.deepEqual(chat.filtrarPersonas(equipo, 'zoe g').map((x) => x.email), [ZOE]);
assert.deepEqual(chat.filtrarPersonas(equipo, 'z').map((x) => x.email), [ZOE, LEO]);

// Número del menú.
const m = (id, de, para, extra = {}) => ({ id, de, para, texto: 'Hola', fecha: '2026-11-16T10:00:00.000Z', leidoPor: [de], ...extra });
const contar = (mensajes, silenciados = {}, eliminados = {}, ahora = '2026-11-16T12:00:00.000Z') =>
  chat.conversacionesSinLeer({ mensajes, grupos: [{ id: 'GR-1', miembros: [ANA, ZOE] }, { id: 'GR-2', miembros: [ZOE] }], eliminados, silenciados, yo: ANA, ahora });
const todos = [m('1', ZOE, 'grupo'), m('2', ZOE, 'GR-1'), m('3', ZOE, 'GR-1'), m('4', ZOE, 'GR-2'), m('5', LEO, ANA), m('6', ANA, LEO)];
assert.equal(contar(todos), 3);
assert.equal(contar(todos, { 'GR-1': null, [LEO]: '2026-11-16T13:00:00.000Z' }), 1);
assert.equal(contar(todos, { 'GR-1': '2026-11-16T11:00:00.000Z' }), 3, 'silencio vencido');
assert.equal(contar([m('7', ZOE, 'GR-1', { menciones: [ANA] })], { 'GR-1': null }), 1, 'te mencionan');
assert.equal(contar(todos, {}, { [LEO]: '2026-11-16T11:00:00.000Z' }), 2);

// El store: en la app guarda en el backend y vuelve a leer; si falla, no cambia nada y avisa.
globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
const conApi = (enTauri) => [{
  name: 'backend-controlado-para-chat',
  enforce: 'pre',
  resolveId(source) { if (source === '../lib/api') return '\0api-chat'; },
  load(id) {
    if (id !== '\0api-chat') return;
    return `export const enTauri = () => ${enTauri};
      export class ErrorBackend extends Error {}
      export const mensajeDeError = e => e.message;
      export const api = new Proxy({}, { get: (_, key) => globalThis.__apiChat[key] });`;
  },
}];
globalThis.window = Object.assign(new EventTarget(), { __TAURI_INTERNALS__: {} });
const servidor = { grupos: [], mensajes: [m('1', ZOE, 'grupo')], conversaciones_sin_leer: [], eliminados: {}, silenciados: {}, fijados: [], reacciones: [] };
const llamadas = [];
globalThis.__apiChat = {
  obtenerChat: async () => structuredClone(servidor),
  enviarChat: async (...a) => { llamadas.push(a); },
  fijarMensajeChat: async (id) => { servidor.fijados = [{ mensaje_id: id, por: ANA, fecha: '' }]; },
  reaccionarChat: async () => { throw new Error('No se pudo'); },
  salirGrupoChat: async () => { throw new Error('No se pudo'); },
};
const { useStore: app } = await cargar('src/store/useStore.ts', conApi(true));
app.setState({ currentEmail: ANA });
await app.getState().cargarChat();
await app.getState().fijarMensajeChat('1', true);
assert.equal(app.getState().fijadosChat[0].mensaje_id, '1');
await app.getState().reaccionarChat('1', '👍');
assert.deepEqual(app.getState().reaccionesChat, []);
assert.equal(await app.getState().salirGrupoChat('GR-1'), false);
assert.match(JSON.stringify(app.getState().toast ?? app.getState().toasts), /No se pudo/);
assert.equal(await app.getState().enviarChat('grupo', ' Hola ', [ZOE], '1'), true);
assert.deepEqual(llamadas, [['grupo', 'Hola', [ZOE], '1']]);

// El mockup (sin backend) hace lo mismo en memoria.
const { useStore: demo } = await cargar('src/store/useStore.ts', conApi(false));
const s = demo.getState;
const yo = s().currentEmail;
const grupo = s().gruposChat.find((g) => g.miembros.includes(yo));
const mias = () => s().reaccionesChat.filter((r) => r.mensaje_id === 'G-2' && r.usuario === yo);
await s().reaccionarChat('G-2', '👍');
await s().reaccionarChat('G-2', '🎉');
assert.equal(mias().length, 2);
await s().reaccionarChat('G-2', '👍');
assert.deepEqual(mias().map((r) => r.emoji), ['🎉']);
await s().silenciarChat('grupo', null);
assert.equal(s().chatsSilenciados.grupo, null);
await s().quitarSilencioChat('grupo');
assert.ok(!('grupo' in s().chatsSilenciados));
await s().agregarAGrupoChat(grupo.id, [ZOE, ZOE]);
assert.equal(s().gruposChat.find((g) => g.id === grupo.id).miembros.filter((x) => x === ZOE).length, 1);
assert.equal(await s().salirGrupoChat(grupo.id), true);
assert.ok(!s().gruposChat.find((g) => g.id === grupo.id).miembros.includes(yo));

console.log('OK: menciones, enlaces a tareas, silencios, reacciones, fijados y grupos del chat.');
