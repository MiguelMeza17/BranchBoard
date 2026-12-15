import type { TipoTarea } from '../types';

/**
 * Deduce el tipo de una tarea nueva a partir de su título y sus detalles (#297), para cuando quien la
 * crea no elige el tipo a mano. Busca palabras clave sin importar tildes ni mayúsculas.
 *
 * Reglas:
 * - Una palabra del **título** pesa 3 veces más que una de los **detalles**.
 * - **Corrección** y **Ajustes** describen la *acción* (se arregla o se retoca algo que ya existe), así que
 *   sus palabras pesan el doble que las de una disciplina: "Corrección etapa" o "Ajustes movimientos"
 *   no son Scripting aunque toquen código, y "Corregir animación del salto" es Corrección, no Animación.
 * - Empate: gana el que aparece antes en `REGLAS` (Corrección primero).
 * - Sin ninguna pista devuelve `null` y quien llama se queda con Scripting, como antes.
 *
 * Formato de las palabras clave (ya normalizadas, sin tildes): `palabra*` = cualquier palabra que
 * empiece así; `palabra` = solo esa palabra exacta; con espacios = esa frase tal cual.
 */
const REGLAS: { tipo: TipoTarea; accion?: boolean; claves: string[] }[] = [
  {
    tipo: 'Corrección',
    accion: true,
    claves: [
      'correcci*', 'corregir*', 'corregid*', 'corrige*', 'corrijo', 'arregl*', 'bug*', 'fix', 'fixes',
      'hotfix*', 'error*', 'falla*', 'fallo*', 'crash*', 'cuelg*', 'glitch*', 'repar*', 'parche*',
      'solucionar*', 'no funciona',
    ],
  },
  {
    tipo: 'Ajustes',
    accion: true,
    claves: [
      'ajust*', 'reajust*', 'retoc*', 'pulir', 'pulid*', 'afin*', 'balance*', 'tweak*', 'calibr*',
      'modific*', 'mejora*', 'tuning',
    ],
  },
  { tipo: 'Testing', claves: ['test*', 'testea*', 'probar', 'prueba', 'pruebas', 'qa'] },
  { tipo: 'Animación', claves: ['animac*', 'animar*', 'animad*', 'animator*', 'anima', 'rig', 'rigging', 'keyframe*'] },
  { tipo: 'Modelado 3D', claves: ['modelo*', 'modelad*', 'malla*', 'mesh*', 'fbx', '3d', 'blender', 'low poly', 'poligono*'] },
  { tipo: 'Modelado 2D', claves: ['sprite*', '2d', 'tileset*', 'tilemap*', 'pixel art', 'pixelart', 'ilustraci*'] },
  { tipo: 'UI/Interfaz', claves: ['ui', 'ux', 'interfaz*', 'interfac*', 'menu*', 'hud', 'boton*', 'pantalla*'] },
  { tipo: 'Música', claves: ['music*', 'cancion*', 'banda sonora', 'soundtrack*', 'ost', 'melodi*'] },
  { tipo: 'Audio', claves: ['audio*', 'sonido*', 'sfx', 'efecto de sonido', 'efectos de sonido', 'voz', 'voces', 'doblaje*'] },
  { tipo: 'Video', claves: ['video*', 'cinematic*', 'trailer*', 'cutscene*', 'grabaci*'] },
  { tipo: 'Imagen', claves: ['imagen*', 'textura*', 'icono*', 'logo*', 'concept art', 'arte conceptual', 'png'] },
  { tipo: 'Scripting', claves: ['script*', 'codigo*', 'programa*', 'logica', 'mecanica*', 'sistema*', 'implementa*'] },
];

const PESO_TITULO = 3;
const PESO_DETALLES = 1;
const MULTIPLICADOR_ACCION = 2;

/** Minúsculas, sin tildes y solo letras/números separados por un espacio. */
export function normalizar(texto: string): string {
  return texto
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, ' ')
    .trim();
}

/** La primera palabra clave de `claves` que aparece en `texto` (ya normalizado), o `null`. */
function buscar(texto: string, palabras: string[], claves: string[]): string | null {
  for (const clave of claves) {
    if (clave.includes(' ')) {
      if (` ${texto} `.includes(` ${clave} `)) return clave;
    } else if (clave.endsWith('*')) {
      const raiz = clave.slice(0, -1);
      const hallada = palabras.find((p) => p.startsWith(raiz));
      if (hallada) return hallada;
    } else if (palabras.includes(clave)) {
      return clave;
    }
  }
  return null;
}

export interface TipoDeducido {
  tipo: TipoTarea;
  /** La palabra del texto que lo decidió (normalizada), para mostrarla. */
  palabra: string;
}

export function inferirTipo(titulo: string, detalles = ''): TipoDeducido | null {
  const t = normalizar(titulo);
  const d = normalizar(detalles);
  const palabrasT = t ? t.split(' ') : [];
  const palabrasD = d ? d.split(' ') : [];

  let mejor: (TipoDeducido & { puntos: number }) | null = null;
  for (const regla of REGLAS) {
    const enTitulo = buscar(t, palabrasT, regla.claves);
    const enDetalles = buscar(d, palabrasD, regla.claves);
    let puntos = (enTitulo ? PESO_TITULO : 0) + (enDetalles ? PESO_DETALLES : 0);
    if (regla.accion) puntos *= MULTIPLICADOR_ACCION;
    if (puntos > 0 && (!mejor || puntos > mejor.puntos)) {
      mejor = { tipo: regla.tipo, palabra: (enTitulo ?? enDetalles)!, puntos };
    }
  }
  return mejor ? { tipo: mejor.tipo, palabra: mejor.palabra } : null;
}
