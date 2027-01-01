// Archivos que se asignan a una tarea. Las listas son las mismas de `recursos.rs`, que es quien decide.
import type { Tarea, TipoTarea } from '../types';

export type Clase = 'imagen' | 'audio' | 'video' | 'script' | 'modelo';

export interface ElementoAssets {
  nombre: string;
  /** Relativa a la carpeta del proyecto: `Assets/Arte/hoja.png`. */
  ruta: string;
  es_carpeta: boolean;
  clase: Clase | null;
  tamano: number;
  modificado: number;
}

export interface ListaAssets {
  elementos: ElementoAssets[];
  recortada: boolean;
}

export interface ArchivoRevisado {
  origen: string;
  nombre: string;
  clase: Clase;
  tamano: number;
  ancho: number | null;
  alto: number | null;
  /** Por qué no se puede recortar; `null` si se puede (solo imágenes y audios). */
  sin_recorte: string | null;
}

export type Recorte =
  | { tipo: 'imagen'; x: number; y: number; ancho: number; alto: number }
  | { tipo: 'audio'; desde: number; hasta: number };

export interface TextoScript {
  texto: string;
  aviso: string | null;
  clases: string[];
  /** Se ve completo y se puede guardar con su misma codificación. */
  editable: boolean;
}

export interface Onda {
  duracion: number;
  picos: number[];
}

export interface DatosAsignacion {
  tarea_id: string;
  origen: string;
  carpeta: string;
  nombre: string;
  reemplazar: boolean;
  recorte: Recorte | null;
  /** El script editado; `null` si se guarda igual. */
  texto: string | null;
}

export type Asignacion = { estado: 'guardado'; ruta: string } | { estado: 'existe'; ruta: string; sugerido: string };

/** Archivo elegido que todavía no se guarda en el proyecto. */
export interface Borrador {
  archivo: ArchivoRevisado;
  recorte: Recorte | null;
  /** Solo scripts: como quedó al editarlo. */
  texto: string | null;
}

/** Qué archivo se muestra: uno del equipo (sin guardar) o uno de Assets. */
export interface Fuente {
  ruta: string;
  delEquipo: boolean;
  nombre: string;
  clase: Clase;
  tamano: number;
  /** Cambia cuando el archivo cambia, para no mostrar el anterior. */
  version: number;
}

export const fuenteDeBorrador = ({ archivo: a }: Borrador): Fuente => ({
  ruta: a.origen, delEquipo: true, nombre: a.nombre, clase: a.clase, tamano: a.tamano, version: 0,
});

export const fuenteDeAssets = (e: ElementoAssets): Fuente => ({
  ruta: e.ruta, delEquipo: false, nombre: e.nombre, clase: e.clase!, tamano: e.tamano, version: e.modificado,
});

export const EXTENSIONES: Record<Clase, string[]> = {
  imagen: ['png', 'jpg', 'jpeg', 'bmp', 'gif', 'tga', 'tif', 'tiff', 'psd', 'exr', 'hdr', 'iff', 'ico', 'svg', 'webp'],
  audio: ['mp3', 'ogg', 'wav', 'aif', 'aiff', 'mod', 'it', 's3m', 'xm'],
  video: ['mp4', 'mov', 'webm', 'm4v', 'avi', 'wmv', 'asf', 'mpg', 'mpeg', 'ogv', 'dv'],
  script: ['cs', 'shader', 'hlsl', 'cginc', 'cg', 'glslinc', 'compute', 'raytrace', 'asmdef', 'asmref', 'uxml', 'uss', 'tss'],
  modelo: ['fbx', 'obj', 'mtl', 'dae', 'blend', 'glb', 'gltf'],
};

const CLASES: Partial<Record<TipoTarea, Clase[]>> = {
  Imagen: ['imagen'],
  Audio: ['audio'],
  Música: ['audio'],
  Video: ['video'],
  Scripting: ['script'],
  'Modelado 3D': ['modelo', 'imagen'],
  Animación: ['modelo', 'video'],
};

/** Lo que acepta la tarea, empezando por lo principal; vacío si a ese tipo no se le asignan archivos. */
export const clasesDeTarea = (tipo: TipoTarea): Clase[] => CLASES[tipo] ?? [];

export const extension = (nombre: string) => (nombre.includes('.') ? nombre.split('.').pop()!.toLowerCase() : '');

export const claseDe = (nombre: string): Clase | null =>
  (Object.keys(EXTENSIONES) as Clase[]).find((c) => EXTENSIONES[c].includes(extension(nombre))) ?? null;

export const NOMBRE_CLASE: Record<Clase, { uno: string; varios: string; icono: string }> = {
  imagen: { uno: 'imagen', varios: 'imágenes', icono: 'imagen' },
  audio: { uno: 'audio', varios: 'audios', icono: 'altavoz' },
  video: { uno: 'video', varios: 'videos', icono: 'video' },
  script: { uno: 'script', varios: 'scripts', icono: 'codigo' },
  modelo: { uno: 'modelo', varios: 'modelos', icono: 'cubo' },
};

// Lo que Unity importa pero WebView2 (Edge) no sabe reproducir. Con lo demás se intenta, y si falla se dice.
const SIN_REPRODUCTOR = ['aif', 'aiff', 'mod', 'it', 's3m', 'xm', 'avi', 'wmv', 'asf', 'mpg', 'mpeg', 'dv'];
export const noSeReproduce = (nombre: string) => SIN_REPRODUCTOR.includes(extension(nombre));

/** Imágenes que dibuja el navegador; las demás las convierte el backend. */
export const IMAGEN_DIRECTA = ['png', 'jpg', 'jpeg', 'bmp', 'gif', 'ico', 'svg', 'webp'];

export const tamanoLegible = (bytes: number) =>
  bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;

/** `1:05`, o con décimas (`1:05,3`) para recortar. */
export function tiempo(segundos: number, decimas = false): string {
  const s = Number.isFinite(segundos) ? Math.max(0, segundos) : 0;
  const t = decimas ? Math.round(s * 10) / 10 : Math.floor(s);
  const resto = decimas ? (t % 60).toFixed(1).replace('.', ',').padStart(4, '0') : String(t % 60).padStart(2, '0');
  return `${Math.floor(t / 60)}:${resto}`;
}

/** Nombre con el que se guarda: un audio recortado sale siempre en `.wav`. */
export const nombreFinal = ({ archivo, recorte }: Borrador) =>
  recorte?.tipo === 'audio' && extension(archivo.nombre) !== 'wav'
    ? archivo.nombre.replace(/\.[^.]*$/, '.wav')
    : archivo.nombre;

/** Aviso si Unity no va a dejar poner el script en un objeto: la clase y el archivo se llaman distinto. */
export function avisoDeClase(nombre: string, clases: string[]): string | null {
  const base = nombre.replace(/\.cs$/i, '');
  if (!/\.cs$/i.test(nombre) || !clases.length || clases.includes(base)) return null;
  return `El archivo se llama "${base}" y la clase "${clases[0]}": Unity puede no dejar ponerlo en un objeto.`;
}

/** Por qué esta persona no puede guardar archivos en la tarea; `null` si puede. Lo mismo exige el backend. */
export function motivoSinAsignar(
  tarea: Tarea,
  d: { correo: string; conSubtareas: boolean; ramaActual: string | null; escritorio: boolean },
): { texto: string; accion?: 'tomar' | 'abrir' } | null {
  if (tarea.estado === 'terminada') return { texto: 'La tarea ya está terminada.' };
  if (!tarea.asignado_a) return { texto: 'Toma la tarea para asignarle archivos: se guardan en su rama.', accion: 'tomar' };
  if (tarea.asignado_a.toLowerCase() !== d.correo.toLowerCase()) return { texto: 'Solo la persona responsable puede asignar archivos.' };
  if (d.conSubtareas) return { texto: 'Esta tarea tiene subtareas: asigna los archivos en ellas.' };
  if (!tarea.rama_asociada) return { texto: 'Esta tarea todavía no tiene rama.' };
  if (d.escritorio && d.ramaActual?.toLowerCase() !== tarea.rama_asociada.toLowerCase())
    return { texto: 'Tu carpeta del proyecto está en otra rama. Ábrela en la de esta tarea para asignar archivos.', accion: 'abrir' };
  return null;
}
