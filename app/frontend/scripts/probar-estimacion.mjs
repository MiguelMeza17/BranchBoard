// Fecha estimada de Avance. Los cuatro primeros casos son los mismos de `avance.rs`: tienen que dar igual.
import assert from 'node:assert/strict';
import { build } from 'vite';

const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/lib/estimacion.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output[0].code;
const { estimarDias } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);

const abierta = (estado = 'por hacer', asignado_a = null) => ({ estado, asignado_a, fecha_completada: null });
const hecha = (fecha_completada) => ({ estado: 'terminada', asignado_a: null, fecha_completada });
const dos = [abierta(), abierta()];
const nuevo = [hecha('2026-11-05'), hecha('2026-11-09'), ...dos];
assert.deepEqual(estimarDias(nuevo, '2026-11-10'), { dias: 7, inicial: false });
assert.deepEqual(estimarDias(nuevo, '2027-02-08'), { dias: 65, inicial: false }, 'parado: se aleja');
assert.deepEqual(estimarDias([hecha('2027-02-05'), hecha('2027-02-07'), ...dos], '2027-02-08'), { dias: 6, inicial: false });
assert.deepEqual(estimarDias(dos, '2026-11-10'), { dias: 7, inicial: true }, 'sin nada terminado hay fecha básica');

// 18 terminadas en 21 días y faltan 25: si siguen así son unos 30 días.
const seguido = Array.from({ length: 18 }, (_, i) => hecha(`2026-11-${String(30 - Math.floor(i * 1.2)).padStart(2, '0')}`));
const aEseRitmo = estimarDias([...seguido, ...Array.from({ length: 25 }, () => abierta())], '2026-11-30').dias;
assert.ok(aEseRitmo >= 27 && aEseRitmo <= 32, `al ritmo actual: ${aEseRitmo}`);

const muchas = Array.from({ length: 20 }, (_, i) => abierta('por hacer', i % 2 ? 'a@x.dev' : 'b@x.dev'));
const dias = (tareas) => estimarDias(tareas, '2026-11-30').dias;
const rapido = dias([...muchas, ...Array.from({ length: 15 }, (_, i) => hecha(`2026-11-${20 + (i % 10)}`))]);
const lento = dias([...muchas, hecha('2026-11-10'), hecha('2026-11-25')]);
assert.ok(rapido < lento, 'más rápido termina antes');
assert.equal(dias(muchas.map((t) => ({ ...t, estado: 'en revisión' }))), dias(muchas), 'solo cuentan las terminadas');
assert.equal(estimarDias([hecha('2026-11-05')], '2026-11-10').dias, 0);
console.log('Estimación de Avance: ok');
