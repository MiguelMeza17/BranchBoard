import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { build } from 'vite';

const cargar = async (entry) => {
  const bundle = await build({ configFile: false, logLevel: 'silent', build: {
    write: false, minify: false, lib: { entry, formats: ['es'] },
  } });
  const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find(c => c.type === 'chunk' && c.isEntry).code;
  return import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);
};
const { EXTENSIONES, avisoDeClase, claseDe, clasesDeTarea, nombreFinal, tiempo } =
  await cargar('src/lib/recursos.ts');

// Las listas de la app son las del backend, que es quien decide.
const rust = readFileSync('../backend/src/recursos.rs', 'utf8');
for (const [clase, lista] of Object.entries(EXTENSIONES)) {
  const nombre = clase[0].toUpperCase() + clase.slice(1);
  const suya = rust.match(new RegExp(`Clase::${nombre} => &\\[([^\\]]*)\\]`))?.[1];
  assert.ok(suya, `no encontré las extensiones de ${clase} en recursos.rs`);
  assert.deepEqual([...suya.matchAll(/"([^"]+)"/g)].map(m => m[1]).sort(), [...lista].sort(), clase);
}

assert.deepEqual(clasesDeTarea('Música'), ['audio']);
assert.deepEqual(clasesDeTarea('Animación'), ['modelo', 'video']);
assert.deepEqual(clasesDeTarea('Modelado 3D')[0], 'modelo');
assert.deepEqual(clasesDeTarea('Sin definir'), []);
assert.equal(claseDe('Foto.Final.PNG'), 'imagen');
assert.equal(claseDe('virus.exe'), null);
assert.equal(claseDe('sin extension'), null);

// Un audio recortado sale en .wav; lo demás conserva su nombre.
const borrador = (nombre, recorte) => ({ archivo: { nombre }, recorte });
const pedazo = { tipo: 'audio', desde: 1, hasta: 2 };
assert.equal(nombreFinal(borrador('tema.v2.mp3', pedazo)), 'tema.v2.wav');
assert.equal(nombreFinal(borrador('tema.mp3', null)), 'tema.mp3');
assert.equal(nombreFinal(borrador('a.WAV', pedazo)), 'a.WAV');
assert.equal(nombreFinal(borrador('a.png', { tipo: 'imagen', x: 0, y: 0, ancho: 1, alto: 1 })), 'a.png');

assert.match(avisoDeClase('Salto.cs', ['DobleSalto']), /"Salto".*"DobleSalto"/);
assert.equal(avisoDeClase('Salto.cs', ['Otra', 'Salto']), null);
assert.equal(avisoDeClase('Salto.cs', []), null);
assert.equal(avisoDeClase('agua.shader', ['X']), null);

assert.equal(tiempo(65.34), '1:05');
assert.equal(tiempo(65.34, true), '1:05,3');
assert.equal(tiempo(59.97, true), '1:00,0');
assert.equal(tiempo(NaN), '0:00');

// Editor de código. En los textos, [ ] marca lo seleccionado y | el cursor.
const { alternarComentario, nuevaLinea, quitarSangria, sangrar, seComentaConBarras } = await cargar('src/lib/edicionCodigo.ts');
const hacer = (fn, marcado) => {
  const a = marcado.search(/[[|]/);
  const b = marcado.includes('[') ? marcado.indexOf(']') - 1 : a;
  const texto = marcado.replace(/[[\]|]/g, '');
  const c = fn(texto, a, b);
  if (!c) return marcado;
  const queda = texto.slice(0, c.desde) + c.nuevo + texto.slice(c.hasta);
  const [x, y] = c.seleccion;
  return x === y ? `${queda.slice(0, x)}|${queda.slice(x)}` : `${queda.slice(0, x)}[${queda.slice(x, y)}]${queda.slice(y)}`;
};
const igual = (fn, antes, despues) => assert.equal(hacer(fn, antes), despues, `${fn.name}: ${JSON.stringify(antes)}`);

// Comentar y volver a hacerlo deja todo como estaba, con el cursor en la misma letra.
for (const [antes, despues] of [
  ['a\n    sal|to();\nb', 'a\n    // sal|to();\nb'],
  ['\tx = 1;|', '\t// x = 1;|'],
  ['  a[b\n\n    c]d\ne', '  // a[b\n\n  //   c]d\ne'],
  // La selección termina al empezar la línea siguiente: esa no se comenta.
  ['x[y\n]z', '// x[y\n]z'],
]) {
  igual(alternarComentario, antes, despues);
  igual(alternarComentario, despues, antes);
}
igual(alternarComentario, '//a|', 'a|');
igual(alternarComentario, '/|/ a', '|a');
// Con una sin comentar se comentan todas: al quitarlo, la que ya lo tenía lo conserva.
igual(alternarComentario, '[// a\nb]', '// [// a\n// b]');
igual(alternarComentario, '// [// a\n// b]', '[// a\nb]');
igual(alternarComentario, '|', '// |');
igual(alternarComentario, 'a // b|', '// a // b|');
assert.ok(seComentaConBarras('A.cs') && seComentaConBarras('agua.shader'));
for (const n of ['a.uss', 'a.uxml', 'a.asmdef']) assert.ok(!seComentaConBarras(n), n);

igual(sangrar, '|a', '    |a');
igual(sangrar, 'ab|c', 'ab  |c');
igual(sangrar, '\tx\n|a', '\tx\n\t|a');
igual(sangrar, 'a[b]c', 'a   |c');
igual(sangrar, 'a[b\n\nc]', '    a[b\n\n    c]');
igual(quitarSangria, '      a|', '  a|');
igual(quitarSangria, '\t\ta|', '\ta|');
igual(quitarSangria, '  |  a', '|a');
igual(quitarSangria, 'a|', 'a|');
igual(quitarSangria, '    [a\n  b\nc]', '[a\nb\nc]');
igual(nuevaLinea, '    a|b', '    a\n    |b');
igual(nuevaLinea, '\t[x]', '\t\n\t|');
igual(nuevaLinea, '  |  a', '  \n  |  a');
console.log('recursos: ok');
