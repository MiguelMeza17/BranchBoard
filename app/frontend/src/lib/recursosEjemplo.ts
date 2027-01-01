// Solo para el navegador (mockup): una carpeta Assets de mentira, en memoria. El escritorio siempre usa el backend.
import {
  claseDe, extension, type ArchivoRevisado, type Asignacion, type Clase, type DatosAsignacion,
  type ElementoAssets, type ListaAssets, type Onda, type TextoScript,
} from './recursos';

const archivos = new Map<string, Blob>();
const guardados = new Map<string, string[]>();
const carpetas = ['Arte', 'Arte/Personajes', 'Arte/UI', 'Arte/UI/Íconos', 'Audio', 'Audio/Música', 'Escenas', 'Modelos', 'Scripts', 'Scripts/Enemigos', 'Videos'];

const dibujo = (color: string, forma: string) =>
  new Blob([`<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 64 64"><g fill="${color}">${forma}</g></svg>`], { type: 'image/svg+xml' });
const CIRCULO = '<circle cx="32" cy="32" r="22"/>';
const POCION = '<path d="M26 8h12v12l12 26a8 8 0 0 1-7 12H21a8 8 0 0 1-7-12l12-26z"/>';
const ESTRELLA = '<path d="M32 6l8 18 20 2-15 13 5 19-18-10-18 10 5-19L4 26l20-2z"/>';
const script = (clase: string) => new Blob([`using UnityEngine;\n\npublic class ${clase} : MonoBehaviour\n{\n    [SerializeField] private float velocidad = 5f;\n\n    private void Update()\n    {\n        transform.Translate(Vector3.forward * velocidad * Time.deltaTime);\n    }\n}\n`]);

function tono(segundos: number, hz: number): Blob {
  const n = 8000 * segundos;
  const v = new DataView(new ArrayBuffer(44 + n * 2));
  const texto = (i: number, t: string) => [...t].forEach((c, k) => v.setUint8(i + k, c.charCodeAt(0)));
  texto(0, 'RIFF'); v.setUint32(4, 36 + n * 2, true); texto(8, 'WAVEfmt ');
  v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, 8000, true); v.setUint32(28, 16000, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  texto(36, 'data'); v.setUint32(40, n * 2, true);
  for (let i = 0; i < n; i++) {
    const t = i / 8000;
    v.setInt16(44 + i * 2, Math.sin(t * hz * 6.283) * 20000 * (0.25 + 0.75 * Math.abs(Math.sin(t * 2.1)) * Math.abs(Math.sin(t * 0.6))), true);
  }
  return new Blob([v], { type: 'audio/wav' });
}

let listo = false;
function preparar() {
  if (listo) return;
  listo = true;
  const poner = (ruta: string, b: Blob) => archivos.set(`Assets/${ruta}`, b);
  poner('Arte/fondo.svg', dibujo('#6366f1', '<path d="M0 64V40l16-14 14 12 12-18 22 20v24z"/>'));
  poner('Arte/Personajes/heroe.svg', dibujo('#22c55e', CIRCULO));
  poner('Arte/Personajes/enemigo.svg', dibujo('#ef4444', CIRCULO));
  poner('Arte/UI/boton.svg', dibujo('#f59e0b', '<rect x="4" y="20" width="56" height="24" rx="8"/>'));
  poner('Arte/UI/Íconos/pocion.svg', dibujo('#ef4444', POCION));
  poner('Arte/UI/Íconos/pocion_mana.svg', dibujo('#3b82f6', POCION));
  poner('Arte/UI/Íconos/estrella.svg', dibujo('#facc15', ESTRELLA));
  poner('Audio/salto.wav', tono(1, 440));
  poner('Audio/Música/nivel1.wav', tono(12, 220));
  poner('Escenas/Nivel1.unity', new Blob(['%YAML 1.1']));
  poner('Scripts/Jugador.cs', script('Jugador'));
  poner('Scripts/Enemigos/Rastreador.cs', script('Rastreador'));
}

const nombreDe = (ruta: string) => ruta.split('/').pop()!;
const simple = (t: string) => t.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

function todos(): ElementoAssets[] {
  preparar();
  const dirs = carpetas.map((c) => ({ nombre: nombreDe(c), ruta: `Assets/${c}`, es_carpeta: true, clase: null, tamano: 0, modificado: 0 }));
  const docs = [...archivos].filter(([r]) => r.startsWith('Assets/')).map(([ruta, b]) => ({
    nombre: nombreDe(ruta), ruta, es_carpeta: false, clase: claseDe(ruta), tamano: b.size, modificado: 1,
  }));
  return [...dirs, ...docs].sort((a, b) => Number(b.es_carpeta) - Number(a.es_carpeta) || a.nombre.localeCompare(b.nombre));
}

export const listarEjemplo = (carpeta: string): ListaAssets => ({
  elementos: todos().filter((e) => e.ruta.slice(0, e.ruta.lastIndexOf('/')) === carpeta), recortada: false,
});

export const buscarEjemplo = (texto: string, clases: Clase[]): ListaAssets => ({
  elementos: todos().filter((e) => (e.es_carpeta || (e.clase && clases.includes(e.clase))) && simple(e.nombre).includes(simple(texto.trim()))),
  recortada: false,
});

const blobDe = (ruta: string) => {
  preparar();
  const b = archivos.get(ruta);
  if (!b) throw new Error(`No se encontró ${ruta}`);
  return b;
};
const urls = new Map<Blob, string>();
export function urlEjemplo(ruta: string): string {
  const b = blobDe(ruta);
  if (!urls.has(b)) urls.set(b, URL.createObjectURL(b));
  return urls.get(b)!;
}

/** Lo que está en la misma carpeta de Assets (un archivo del equipo no tiene vecinos en el navegador). */
export const partesEjemplo = (ruta: string) => {
  const carpeta = ruta.slice(0, ruta.lastIndexOf('/') + 1);
  return [...archivos.keys()].filter((r) => r !== ruta && r.startsWith(carpeta)).map((r) => ({ nombre: nombreDe(r), ruta: r }));
};

/** El navegador entrega el archivo, no su ruta: se le da una inventada. */
export function registrarEjemplo(f: File): string {
  const ruta = `equipo/${archivos.size}/${f.name}`;
  archivos.set(ruta, f);
  return ruta;
}

export async function revisarEjemplo(rutas: string[], clases: Clase[]): Promise<ArchivoRevisado[]> {
  return Promise.all(rutas.map(async (origen) => {
    const nombre = nombreDe(origen);
    const clase = claseDe(nombre);
    if (!clase || !clases.includes(clase)) throw new Error(`"${nombre}" no va en esta tarea`);
    const b = blobDe(origen);
    const medida = clase === 'imagen' ? await createImageBitmap(b).catch(() => null) : null;
    const abre = clase === 'imagen' ? !!medida : clase !== 'audio' || ['mp3', 'ogg', 'wav'].includes(extension(nombre));
    return {
      origen, nombre, clase, tamano: b.size, ancho: medida?.width ?? null, alto: medida?.height ?? null,
      sin_recorte: abre ? null : `BranchBoard no puede abrir .${extension(nombre)}: se guarda sin recortar`,
    };
  }));
}

export const clasesEjemplo = (texto: string) =>
  [...texto.replace(/\/\/.*/g, '').matchAll(/class (\w+)\s*:\s*MonoBehaviour/g)].map((m) => m[1]);

export async function scriptEjemplo(ruta: string): Promise<TextoScript> {
  const texto = await blobDe(ruta).text();
  return { texto, aviso: null, clases: clasesEjemplo(texto), editable: true };
}

export async function ondaEjemplo(ruta: string): Promise<Onda> {
  const ctx = new AudioContext();
  const a = await ctx.decodeAudioData(await blobDe(ruta).arrayBuffer());
  void ctx.close();
  const d = a.getChannelData(0);
  const n = 600;
  const paso = d.length / n;
  const picos = Array.from({ length: n }, (_, i) => d.subarray(Math.floor(i * paso), Math.floor((i + 1) * paso)).reduce((m, v) => Math.max(m, Math.abs(v)), 0));
  return { duracion: a.duration, picos };
}

export async function asignarEjemplo(d: DatosAsignacion): Promise<Asignacion> {
  const ruta = `${d.carpeta}/${d.nombre}`;
  let b = blobDe(d.origen);
  if (archivos.has(ruta) && !d.reemplazar) {
    const [, base, ext] = /^(.*?)(\.[^.]*)?$/.exec(d.nombre)!;
    let n = 2;
    while (archivos.has(`${d.carpeta}/${base} ${n}${ext}`)) n++;
    return { estado: 'existe', ruta, sugerido: `${base} ${n}${ext}` };
  }
  if (d.recorte?.tipo === 'imagen') {
    const { x, y, ancho, alto } = d.recorte;
    const lienzo = new OffscreenCanvas(ancho, alto);
    lienzo.getContext('2d')!.drawImage(await createImageBitmap(b), -x, -y);
    b = await lienzo.convertToBlob({ type: 'image/png' });
  }
  if (d.texto !== null) b = new Blob([(await b.text()).includes('\r\n') ? d.texto.replace(/\n/g, '\r\n') : d.texto]);
  archivos.set(ruta, b);
  guardados.set(d.tarea_id, [...new Set([...(guardados.get(d.tarea_id) ?? []), ruta])]);
  return { estado: 'guardado', ruta };
}

export const deTareaEjemplo = (tareaId: string) => todos().filter((e) => guardados.get(tareaId)?.includes(e.ruta));
