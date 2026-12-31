import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import ts from 'typescript';

// Una función de `api.ts` que nadie llama suele ser una acción que solo cambia la pantalla (#335).
// Aquí van únicamente las que están así a propósito.
const EXCEPCIONES = {
  hayOperacionEnCurso: 'el backend ya impide cerrar la app y el proyecto por su cuenta',
  listarPapelera: 'la Papelera sale de `listarTareas`, que trae también las eliminadas',
  enviarMensaje: '"Enviar mensaje" del perfil abre el chat, que usa `enviarChat`',
  actualizarConfiguracionProyecto: 'no hay ajustes sueltos en pantalla; el nombre y la imagen tienen su función',
  listarTusProyectos: 'el menú arma la lista con los workspaces locales y los proyectos del servidor',
  vincularProyectoServidor: 'el backend vincula solo al entrar al proyecto',
  abrirUnityCloud: 'ningún botón lo ofrece hoy',
  volverADev: 'pendiente: falta el botón de la doble toma (#97)',
  cambiarARamaTarea: '`abrirEnUnity` ya cambia de rama',
  datosAvanceSprint: 'Avance calcula las curvas con las tareas cargadas',
  datosAvanceBacklog: 'igual que `datosAvanceSprint`',
  datosAvanceGeneral: 'igual que `datosAvanceSprint`',
  conversacionesSinLeer: 'el menú lo calcula en `lib/chat.ts`, sin contar las silenciadas',
};

const leer = (ruta) => ts.createSourceFile(ruta, readFileSync(ruta, 'utf8'), ts.ScriptTarget.Latest, true, ruta.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
const recorrer = (nodo, ver) => { ver(nodo); ts.forEachChild(nodo, (h) => recorrer(h, ver)); };

const funciones = new Set();
const usadas = new Set();
recorrer(leer('src/lib/api.ts'), (n) => {
  if (ts.isVariableDeclaration(n) && n.name.getText() === 'api' && ts.isObjectLiteralExpression(n.initializer)) {
    for (const p of n.initializer.properties) funciones.add(p.name.getText());
  }
});
assert.ok(funciones.size > 50, 'no se encontró el objeto `api`');
for (const archivo of readdirSync('src', { recursive: true })) {
  if (!/\.tsx?$/.test(archivo)) continue;
  recorrer(leer(join('src', archivo)), (n) => {
    if (ts.isPropertyAccessExpression(n) && n.expression.getText() === 'api') usadas.add(n.name.text);
  });
}

const sinUsar = [...funciones].filter((f) => !usadas.has(f));
const nuevas = sinUsar.filter((f) => !(f in EXCEPCIONES));
const sobran = Object.keys(EXCEPCIONES).filter((f) => !sinUsar.includes(f));
assert.deepEqual(nuevas, [], `Funciones de api.ts que nadie llama: ${nuevas.join(', ')}`);
assert.deepEqual(sobran, [], `Excepciones que ya no hacen falta: ${sobran.join(', ')}`);
console.log(`api.ts: ${funciones.size} funciones, ${sinUsar.length} sin usar a propósito.`);
