import assert from 'node:assert/strict';
import { build } from 'vite';

const bundle = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/lib/niveles.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(bundle) ? bundle[0] : bundle).output.find(c => c.type === 'chunk' && c.isEntry).code;
const { nivelDeRama, nombresDeRamas, motivoNoCrearSubtarea, alertaDeNivel } =
  await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);

const t = (id, padre, extra = {}) => ({ id, titulo: id, tarea_padre_id: padre, rama_asociada: null, estado: 'en producción', tipo: 'Scripting', eliminada: false, ...extra });
const tareas = [t('T-1', null, { rama_asociada: '/main/dev/Correcciones' })];
tareas.push(t('T-1-1', 'T-1', { rama_asociada: '/main/dev/Correcciones/Etapa1' }));
for (const titulo of ['Otra', 'Seis', 'Siete', 'Ocho']) {
  const padre = tareas.at(-1);
  tareas.push(t(`${padre.id}-1`, padre.id, { titulo }));
}

assert.deepEqual(tareas.map(x => nivelDeRama(x, tareas)), [3, 4, 5, 6, 7, 8]);
assert.deepEqual(tareas.map(x => alertaDeNivel(nivelDeRama(x, tareas))), ['amarilla', 'amarilla', 'naranja', 'roja', 'roja', 'roja']);
assert.deepEqual(nombresDeRamas(tareas[2], tareas), ['main', 'dev', 'Correcciones', 'Etapa1', 'Otra']);
// Se puede desde todas menos la última.
assert.deepEqual(tareas.map(x => !motivoNoCrearSubtarea(x, tareas)), [true, true, true, true, true, false]);
assert.match(motivoNoCrearSubtarea(tareas[5], tareas), /máximo 8/);
// El estado de la tarea no lo impide; una "En espera" sí, porque todavía no tiene rama propia.
assert.equal(motivoNoCrearSubtarea({ ...tareas[1], estado: 'terminada' }, tareas), undefined);
assert.match(motivoNoCrearSubtarea({ ...tareas[1], tipo: 'Sin definir' }, tareas), /En espera/);
// Una rama más honda que su tarea cuenta por la rama.
assert.equal(nivelDeRama(t('T-2', null, { rama_asociada: '/main/dev/a/b/c' }), []), 5);
// Un ciclo en los datos no cuelga la ventana.
const a = t('A', 'B'), b = t('B', 'A');
assert.equal(nivelDeRama(a, [a, b]), 4);
console.log('OK: niveles, colores de la alerta, límite de 8 y motivos de bloqueo.');
