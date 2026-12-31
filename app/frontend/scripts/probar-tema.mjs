// Modo claro y oscuro: preferencia guardada, seguir a Windows y la misma regla en `public/tema.js`.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { build } from 'vite';
import { variablesDeTema } from '../colores.js';

const guardado = new Map();
let sistemaOscuro = true;
let alCambiar;
const almacen = { getItem: (k) => guardado.get(k) ?? null, setItem: (k, v) => guardado.set(k, v) };
const matchMedia = (q) => ({
  matches: q.includes('color-scheme') ? sistemaOscuro : false,
  addEventListener: (_, f) => { alCambiar = f; },
});
globalThis.window = Object.assign(new EventTarget(), { localStorage: almacen, matchMedia });
globalThis.document = { documentElement: { dataset: {} } };
const html = document.documentElement.dataset;

const bundle = await build({ configFile: false, logLevel: 'silent', define: { 'process.env.NODE_ENV': '"production"' }, build: {
  write: false, minify: false, lib: { entry: 'src/lib/tema.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find((c) => c.type === 'chunk' && c.isEntry).code;
const { useTema, elegirTema, seguirSistema, conAlfa } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);

const antesDePintar = () => {
  const d = { documentElement: { dataset: {} } };
  new Function('localStorage', 'matchMedia', 'document', readFileSync('public/tema.js', 'utf8'))(almacen, matchMedia, d);
  return d.documentElement.dataset.tema;
};
seguirSistema();
assert.equal(html.tema, 'oscuro', 'sin elegir nada sigue oscura');
for (const p of ['claro', 'oscuro', 'sistema']) {
  for (sistemaOscuro of [true, false]) {
    elegirTema(p);
    const esperado = p === 'sistema' ? (sistemaOscuro ? 'oscuro' : 'claro') : p;
    assert.equal(html.tema, esperado);
    assert.equal(antesDePintar(), esperado, `antes de pintar: ${p}`);
    assert.equal(guardado.get('branchboard:tema'), p);
  }
}
sistemaOscuro = true;
alCambiar();
assert.equal(useTema.getState().tema, 'oscuro', 'sigue a Windows');
elegirTema('claro');
alCambiar();
assert.equal(html.tema, 'claro', 'lo elegido a mano no cambia con Windows');
assert.match(conAlfa('var(--t-azul)', '55'), /var\(--t-azul\) 33\.3%/);
const [oscuro, claro] = Object.values(variablesDeTema);
assert.deepEqual(Object.keys(oscuro), Object.keys(claro));
console.log('Tema: ok');
process.exit(0);
