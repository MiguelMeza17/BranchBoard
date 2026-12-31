import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { build } from 'vite';

// Proyecto, copias de seguridad, reporte de base de datos, documentos y paneles vistos con Tauri simulado:
// cada acción llama a su comando con los argumentos que espera Rust, y un fallo no deja un cambio falso.
const resultado = await build({
  configFile: false,
  logLevel: 'silent',
  build: { write: false, minify: false, lib: { entry: 'src/store/useStore.ts', formats: ['es'] } },
});
const salida = Array.isArray(resultado) ? resultado[0] : resultado;
const codigo = salida.output.find((x) => x.type === 'chunk' && x.isEntry).code;

let llamadas = [];
let respuestas = {};
globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.window = Object.assign(new EventTarget(), {
  __TAURI_INTERNALS__: {
    invoke: async (comando, args = {}) => {
      llamadas.push([comando, args]);
      assert.ok(comando in respuestas, `comando inesperado: ${comando}`);
      const r = respuestas[comando];
      return structuredClone(typeof r === 'function' ? await r(args) : r);
    },
  },
});
const { useStore } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
const get = useStore.getState;
const falla = () => { throw { codigo: 'validacion', mensaje: 'No se pudo' }; };
const de = (comando) => llamadas.filter(([c]) => c === comando).map(([, a]) => a);
const correo = 'admin@example.test';
const usuario = { email: correo, nombre: 'Ana', apellido: 'Prueba', rol: 'Administrador', fecha_alta: '2026-12-30' };
const vacio = {
  listar_tareas: [], listar_ediciones_pendientes: [], listar_commits: [], listar_sprints: [], listar_documentos: [],
  cambios_pendientes: { rama_actual: '/main/dev', archivos: [], actividad: [] },
};
function preparar(mas = {}) {
  llamadas = [];
  respuestas = { ...vacio, ...mas };
  useStore.setState({
    proyectoActual: 'Juego', workspaceActual: 'Juego-ws', proyectoLocal: null, currentEmail: correo, usuarios: [usuario],
    imagenProyecto: null, vistos: {}, vistosCargados: true, backups: [], documentos: [], toast: null,
    revisionEquipo: get().revisionEquipo + 1,
  });
}
const esFallo = () => assert.deepEqual([get().toast?.tone, get().toast?.msg], ['danger', 'No se pudo']);

// Nombre: solo cambia con la respuesta del backend; el workspace conserva el suyo.
let soltar;
preparar({ renombrar_proyecto: () => new Promise((r) => { soltar = () => r({ clave: 'nombre_proyecto', valor: 'Juego 2' }); }) });
const renombrando = get().renombrarProyecto('  Juego 2 ');
assert.equal(get().proyectoActual, 'Juego');
assert.equal(get().toast, null, 'sin mensaje de éxito antes de la respuesta');
await Promise.resolve();
soltar();
assert.equal(await renombrando, true);
assert.deepEqual(de('renombrar_proyecto'), [{ nombre: 'Juego 2' }]);
assert.deepEqual([get().proyectoActual, get().workspaceActual], ['Juego 2', 'Juego-ws']);
preparar({ renombrar_proyecto: falla });
assert.equal(await get().renombrarProyecto('Otro'), false);
assert.equal(get().proyectoActual, 'Juego');
esFallo();

// Configuración e imagen.
preparar({ obtener_configuracion_proyecto: { nombre: 'Juego 3', imagen: 'data:image/png;base64,AA' } });
await get().cargarConfiguracionProyecto();
assert.deepEqual([get().proyectoActual, get().imagenProyecto], ['Juego 3', 'data:image/png;base64,AA']);
preparar({ obtener_configuracion_proyecto: { nombre: null, imagen: null } });
await get().cargarConfiguracionProyecto();
assert.equal(get().proyectoActual, 'Juego', 'sin nombre guardado se deja el que había');
preparar({ subir_imagen_proyecto: 'data:image/png;base64,BB' });
await get().subirImagenProyecto('D:/fotos/logo.png');
assert.deepEqual(de('subir_imagen_proyecto'), [{ ruta: 'D:/fotos/logo.png' }]);
assert.equal(get().imagenProyecto, 'data:image/png;base64,BB');
preparar({ subir_imagen_proyecto: falla });
await get().subirImagenProyecto('D:/fotos/logo.txt');
assert.equal(get().imagenProyecto, null);
esFallo();

// Copias de seguridad.
const copia = { id: 'branchboard_2026-12-01_10-00-00.db', fecha: '2026-12-01 10:00', tamano: '2 MB' };
const guardada = { id: 'branchboard_2026-12-30_10-00-00.db', fecha: '2026-12-30 10:00', tamano: '3 MB', nota: 'Guardada' };
let copias = [copia];
const conCopias = {
  listar_backups: () => ({ actual: { id: 'actual', fecha: '', tamano: '3 MB' }, copias }),
  proyecto_en_el_servidor: null,
};
preparar({ ...conCopias, restaurar_backup: () => { copias = [guardada, copia]; return copia; } });
await get().cargarBackups();
assert.deepEqual([get().backups, get().tamanoActual, get().backupsEnServidor], [[copia], '3 MB', false]);
llamadas = [];
const version = get().versionDatos;
const revision = get().revisionEquipo;
await get().restaurarBackup(copia.id);
assert.deepEqual(llamadas[0], ['restaurar_backup', { nombre: copia.id }]);
for (const c of ['listar_commits', 'listar_tareas', 'listar_sprints', 'listar_documentos', 'listar_backups', 'cambios_pendientes']) {
  assert.equal(de(c).length, 1, `tras restaurar se vuelve a leer ${c}`);
}
assert.ok(get().versionDatos > version && get().revisionEquipo > revision);
assert.deepEqual(get().backups, [guardada, copia]);
preparar({ ...conCopias, restaurar_backup: falla });
useStore.setState({ backups: [copia] });
await get().restaurarBackup(copia.id);
assert.deepEqual(llamadas.map(([c]) => c), ['restaurar_backup']);
assert.deepEqual(get().backups, [copia]);
esFallo();
preparar({ ...conCopias, proyecto_en_el_servidor: '11111111-2222-4333-8444-555555555555' });
await get().cargarBackups();
assert.equal(get().backupsEnServidor, true, 'la pantalla quita "Restaurar" con el proyecto en el servidor');

// Reporte de base de datos.
preparar({ solicitar_accion_bd: [{ id: 'N-1' }] });
assert.equal(await get().reportarProblemaBd(' Faltan tareas '), true);
assert.deepEqual(de('solicitar_accion_bd'), [{ motivo: 'Faltan tareas' }]);
assert.equal(get().toast.tone, 'ok');
preparar({ solicitar_accion_bd: falla });
assert.equal(await get().reportarProblemaBd('Faltan tareas'), false);
esFallo();

// Documentos por su ruta (botón y arrastrar a la ventana).
const documento = { id: 'D-1', nombre: 'guia.pdf', tamano: 5, subido_por: correo, fecha: '2026-12-30', pendiente: false };
preparar({ subir_documentos: [documento], listar_documentos: [documento] });
await get().subirDocumentosRutas(['D:/guia.pdf']);
assert.deepEqual(de('subir_documentos'), [{ archivos: ['D:/guia.pdf'] }]);
assert.deepEqual(get().documentos, [documento]);
preparar({ subir_documentos: falla });
await get().subirDocumentosRutas(['D:/guia.pdf']);
assert.deepEqual(get().documentos, []);
esFallo();

// Paneles vistos: no se escribe nada hasta leer lo guardado, ni se repite la misma huella.
preparar({ obtener_vistos: { '/scrum': 'h1' }, marcar_visto: null });
useStore.setState({ vistosCargados: false });
get().marcarVisto('/scrum', 'h0');
assert.deepEqual(llamadas, []);
await get().cargarVistos();
assert.deepEqual(get().vistos, { '/scrum': 'h1' });
llamadas = [];
get().marcarVisto('/scrum', 'h1');
assert.deepEqual(llamadas, [], 'la misma huella no se vuelve a guardar');
get().marcarVisto('/scrum', 'h2');
get().marcarVisto('/scrum', 'h2');
assert.deepEqual(de('marcar_visto'), [{ panel: '/scrum', huella: 'h2' }]);
respuestas.marcar_visto = falla;
get().marcarVisto('/scrum', 'h3');
await new Promise((r) => setTimeout(r, 0));
assert.deepEqual(get().vistos, { '/scrum': 'h2' }, 'si no se guardó, el punto vuelve');
esFallo();

// Los nombres de los argumentos son los del comando en Rust (Tauri los espera en camelCase).
const rust = ['proyecto', 'datos', 'notificaciones', 'vistos', 'documentos', 'subir_proyecto']
  .map((m) => readFileSync(new URL(`../../backend/src/comandos/${m}.rs`, import.meta.url), 'utf8')).join('\n');
const esperados = {
  renombrar_proyecto: ['nombre'], obtener_configuracion_proyecto: [], subir_imagen_proyecto: ['ruta'],
  listar_backups: [], restaurar_backup: ['nombre'], proyecto_en_el_servidor: [], solicitar_accion_bd: ['motivo'],
  subir_documentos: ['archivos'], marcar_visto: ['panel', 'huella'], obtener_vistos: [],
};
for (const [comando, argumentos] of Object.entries(esperados)) {
  const firma = rust.match(new RegExp(`#\\[tauri::command[^\\]]*\\]\\s*pub (?:async )?fn ${comando}\\(([^)]*)\\)`));
  assert.ok(firma, `no existe el comando ${comando}`);
  const nombres = [...firma[1].matchAll(/(\w+):\s/g)].map((m) => m[1]).filter((n) => !['estado', 'app'].includes(n));
  assert.deepEqual(nombres, argumentos, `argumentos de ${comando}`);
}

console.log('Conexión del proyecto: nombre, imagen, copias, reporte, documentos y paneles vistos llaman al backend; los fallos no dejan cambios falsos.');
process.exit(0);
