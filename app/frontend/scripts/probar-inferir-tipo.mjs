import assert from 'node:assert/strict';
import { build } from 'vite';

// Pruebas de la deducción del tipo de tarea por palabras clave (#297).
const resultado = await build({ configFile: false, logLevel: 'silent', build: {
  write: false, minify: false, lib: { entry: 'src/lib/inferirTipo.ts', formats: ['es'] },
} });
const codigo = (Array.isArray(resultado) ? resultado[0] : resultado).output.find(x => x.type === 'chunk' && x.isEntry).code;
const { inferirTipo } = await import(`data:text/javascript;base64,${Buffer.from(codigo).toString('base64')}`);

const tipo = (titulo, detalles) => inferirTipo(titulo, detalles)?.tipo ?? 'Scripting';

// Los casos que pidió Miguel.
assert.equal(tipo('Corrección etapa'), 'Corrección');
assert.equal(tipo('Ajustes movimientos'), 'Ajustes');
assert.equal(tipo('CORRECCION ETAPA 2'), 'Corrección', 'sin tildes ni mayúsculas');
assert.equal(inferirTipo('Corrección etapa').palabra, 'correccion');

// Corrección y Ajustes (la acción) ganan a la disciplina que tocan.
assert.equal(tipo('Corregir animación del salto'), 'Corrección');
assert.equal(tipo('Ajustar colisiones del nivel 1'), 'Ajustes');
assert.equal(tipo('Arreglar parpadeo de sombras'), 'Corrección');
assert.equal(tipo('[Corrección] Hitbox del combo se desalinea al girar'), 'Corrección');
assert.equal(tipo('Corregir ajuste de cámara'), 'Corrección', 'empate de acciones: Corrección');

// Disciplinas.
assert.equal(tipo('Modelo 3D del cofre'), 'Modelado 3D');
assert.equal(tipo('Exportar el .fbx de la espada'), 'Modelado 3D');
assert.equal(tipo('Sprites del jugador'), 'Modelado 2D');
assert.equal(tipo('Animación de caminar'), 'Animación');
assert.equal(tipo('Menú de pausa'), 'UI/Interfaz');
assert.equal(tipo('HUD de vida'), 'UI/Interfaz');
assert.equal(tipo('Sonido de pasos'), 'Audio');
assert.equal(tipo('Efectos de sonido del jefe'), 'Audio');
assert.equal(tipo('Música del nivel 2'), 'Música');
assert.equal(tipo('Cinemática de entrada'), 'Video');
assert.equal(tipo('Texturas del bosque'), 'Imagen');
assert.equal(tipo('Probar el guardado'), 'Testing');
assert.equal(tipo('Sistema de inventario'), 'Scripting');

// Sin pistas: Scripting, como antes.
assert.equal(inferirTipo('Movimiento del jugador'), null);
assert.equal(inferirTipo('Enemigo volador'), null);
assert.equal(inferirTipo(''), null);
assert.equal(tipo('Animales del bosque'), 'Scripting', '"animal" no es Animación');

// El título pesa más que los detalles; la acción en los detalles gana si el título no dice nada.
assert.equal(tipo('Menú principal', 'hay que modificar el botón y su sonido'), 'UI/Interfaz');
assert.equal(tipo('Enemigo volador', 'Corregir que atraviesa paredes'), 'Corrección');
assert.equal(tipo('Modelo del cofre', 'ajustar la escala'), 'Modelado 3D');

console.log('inferirTipo: todas las pruebas pasaron');
