// Lo que hacen Tab, Entrar y "Comentar" en el editor de código. Solo calculan: la pantalla aplica el cambio.
import { extension } from './recursos';

/** Cambiar `desde`–`hasta` por `nuevo` y dejar seleccionado `seleccion`. */
export interface Cambio {
  desde: number;
  hasta: number;
  nuevo: string;
  seleccion: [number, number];
}

/** En cada línea: dónde se toca, cuántas letras se quitan y qué se pone. */
interface Retoque {
  en: number;
  quita: number;
  pone: string;
}

const ANCHO = 4;
const CON_BARRAS = ['cs', 'shader', 'hlsl', 'cginc', 'cg', 'glslinc', 'compute', 'raytrace'];

/** Si en ese archivo una línea se comenta con `//` (en `.uxml`, `.uss` o `.asmdef` lo dañaría). */
export const seComentaConBarras = (nombre: string) => CON_BARRAS.includes(extension(nombre));

export const sangriaDe = (linea: string) => /^[ \t]*/.exec(linea)![0];

/** Con qué sangra el archivo: tabulaciones o cuatro espacios. */
function unidad(texto: string): string {
  const con = (c: string) => texto.split('\n').filter((l) => l.startsWith(c)).length;
  return con('\t') > con('  ') ? '\t' : ' '.repeat(ANCHO);
}

/** Retoca las líneas que toca la selección. Una que termina justo al empezar otra línea no la incluye. */
function porLineas(texto: string, a: number, b: number, retocar: (lineas: string[]) => (Retoque | null)[]): Cambio | null {
  const ultima = b > a && texto[b - 1] === '\n' ? b - 1 : b;
  const desde = texto.lastIndexOf('\n', a - 1) + 1;
  const fin = texto.indexOf('\n', ultima);
  const hasta = fin < 0 ? texto.length : fin;
  const lineas = texto.slice(desde, hasta).split('\n');
  const retoques = retocar(lineas);
  if (!retoques.some(Boolean)) return null;
  const mover = (p: number) => {
    let inicio = desde;
    let corrido = 0;
    for (const [i, r] of retoques.entries()) {
      const en = inicio + (r?.en ?? 0);
      if (r && p >= en) corrido += p < en + r.quita ? r.pone.length - (p - en) : r.pone.length - r.quita;
      inicio += lineas[i].length + 1;
    }
    return p + corrido;
  };
  const nuevo = lineas.map((l, i) => {
    const r = retoques[i];
    return r ? l.slice(0, r.en) + r.pone + l.slice(r.en + r.quita) : l;
  }).join('\n');
  return { desde, hasta, nuevo, seleccion: [mover(a), mover(b)] };
}

/** Pone `//` en las líneas seleccionadas, o lo quita si todas lo tienen. Las vacías no cuentan. */
export function alternarComentario(texto: string, a: number, b: number): Cambio | null {
  return porLineas(texto, a, b, (lineas) => {
    const cuenta = (l: string) => lineas.length === 1 || !!l.trim();
    const suyas = lineas.filter(cuenta);
    if (suyas.length && suyas.every((l) => l.trimStart().startsWith('//'))) {
      return lineas.map((l) => {
        if (!cuenta(l)) return null;
        const en = sangriaDe(l).length;
        return { en, quita: l[en + 2] === ' ' ? 3 : 2, pone: '' };
      });
    }
    // Todas a la misma altura, para que se lean como un bloque.
    const en = Math.min(...suyas.map((l) => sangriaDe(l).length));
    return lineas.map((l) => (cuenta(l) ? { en, quita: 0, pone: '// ' } : null));
  });
}

/** Tab: sangra donde está el cursor, o todas las líneas si hay varias seleccionadas. */
export function sangrar(texto: string, a: number, b: number): Cambio | null {
  const u = unidad(texto);
  if (texto.slice(a, b).includes('\n')) {
    return porLineas(texto, a, b, (lineas) => lineas.map((l) => (l.trim() ? { en: 0, quita: 0, pone: u } : null)));
  }
  const columna = a - (texto.lastIndexOf('\n', a - 1) + 1);
  const nuevo = u === '\t' ? u : ' '.repeat(ANCHO - (columna % ANCHO));
  return { desde: a, hasta: b, nuevo, seleccion: [a + nuevo.length, a + nuevo.length] };
}

/** Mayús + Tab: quita un nivel. */
export function quitarSangria(texto: string, a: number, b: number): Cambio | null {
  return porLineas(texto, a, b, (lineas) => lineas.map((l) => {
    const quita = l.startsWith('\t') ? 1 : Math.min(ANCHO, /^ */.exec(l)![0].length);
    return quita ? { en: 0, quita, pone: '' } : null;
  }));
}

/** Entrar: la línea nueva empieza a la misma altura. */
export function nuevaLinea(texto: string, a: number, b: number): Cambio {
  const nuevo = `\n${sangriaDe(texto.slice(texto.lastIndexOf('\n', a - 1) + 1, a))}`;
  return { desde: a, hasta: b, nuevo, seleccion: [a + nuevo.length, a + nuevo.length] };
}
