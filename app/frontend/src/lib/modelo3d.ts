// Lee un modelo 3D para mostrarlo. Nada sale del equipo: cada textura se busca entre las que el backend
// encontró cerca del modelo (o entre lo que se está asignando con él). Este archivo trae three.js: solo lo
// carga el visor, al abrir un modelo.
import {
  Color, Material, Mesh, Object3D, Points, Skeleton, SkinnedMesh, Texture, TextureLoader, LoadingManager,
  type AnimationClip, type BufferGeometry,
} from 'three';
import { TGALoader } from 'three/examples/jsm/loaders/TGALoader.js';
import { api } from './api';
import { extension, IMAGEN_DIRECTA, type Fuente } from './recursos';

export interface Modelo {
  raiz: Object3D;
  animaciones: AnimationClip[];
  /** Metros por unidad del archivo. */
  escala: number;
  /** Archivos que nombra y no aparecieron o no se pudieron leer. */
  faltan: string[];
}

export interface Datos {
  poligonos: number;
  vertices: number;
  huesos: number;
  materiales: number;
}

const GRIS = new Color(0xb9bcc4);
const baseDe = (url: string) => {
  const fin = url.split(/[\\/]/).pop() ?? url;
  try { return decodeURIComponent(fin); } catch { return fin; }
};
const propia = (url: string) => /^(blob|data):/.test(url);

export const mallasDe = (raiz: Object3D) => {
  const mallas: Mesh[] = [];
  raiz.traverse((o) => { if (o instanceof Mesh) mallas.push(o); });
  return mallas;
};
export const materialesDe = (m: Mesh) => (Array.isArray(m.material) ? m.material : [m.material]) as Material[];

async function bajar(f: Fuente): Promise<Response> {
  const r = await fetch(await api.urlParaVer(f.ruta, f.delEquipo));
  if (!r.ok) throw new Error(`No se pudo leer ${f.nombre}`);
  return r;
}

/** `junto`: lo demás que se está asignando a la vez, que puede traer sus texturas. */
export async function cargarModelo(fuente: Fuente, junto: Fuente[]): Promise<Modelo> {
  const ext = extension(fuente.nombre);
  const partes = new Map<string, Fuente>();
  for (const p of await api.partesModelo(fuente.ruta, fuente.delEquipo)) partes.set(p.nombre.toLowerCase(), { ...fuente, ...p });
  for (const j of junto) if (j.clase === 'imagen' || extension(j.nombre) === 'mtl') partes.set(j.nombre.toLowerCase(), j);

  const direcciones = new Map<string, string>();
  await Promise.all([...partes].filter(([nombre]) => extension(nombre) !== 'mtl').map(async ([nombre, p]) => {
    const url = await (IMAGEN_DIRECTA.includes(extension(nombre)) ? api.urlParaVer(p.ruta, p.delEquipo) : api.miniaturaRecurso(p.ruta, 2048, p.delEquipo)).catch(() => null);
    if (url) direcciones.set(nombre, url);
  }));

  const faltan = new Set<string>();
  const manejador = new LoadingManager();
  manejador.setURLModifier((url) => {
    if (propia(url)) return url;
    const nombre = baseDe(url);
    const hay = direcciones.get(nombre.toLowerCase());
    if (!hay && nombre) faltan.add(nombre);
    return hay ?? 'data:,';
  });
  // Una .tga de afuera ya viene convertida; la que va dentro del modelo, no.
  const tga = new TextureLoader(manejador);
  const normal = tga.load.bind(tga);
  tga.load = (url, ...resto) => (manejador.resolveURL(url).startsWith('blob:')
    ? (new TGALoader(manejador).load(url, ...(resto as [])) as unknown as ReturnType<typeof normal>)
    : normal(url, ...resto));
  manejador.addHandler(/\.tga$/i, tga);
  const texturas = new Promise<void>((listo) => { manejador.onLoad = listo; });
  // Así `onLoad` llega siempre, también cuando el modelo no pide nada.
  manejador.itemStart('modelo');

  const respuesta = await bajar(fuente);
  let raiz: Object3D;
  let animaciones: AnimationClip[] = [];
  let escala = 1;
  if (ext === 'fbx') {
    const { FBXLoader } = await import('three/examples/jsm/loaders/FBXLoader.js');
    raiz = new FBXLoader(manejador).parse(await respuesta.arrayBuffer(), '');
    animaciones = raiz.animations;
    // En FBX la unidad es el centímetro.
    escala = (Number(raiz.userData.unitScaleFactor) || 1) / 100;
  } else if (ext === 'obj') {
    const { OBJLoader } = await import('three/examples/jsm/loaders/OBJLoader.js');
    const texto = await respuesta.text();
    const lector = new OBJLoader(manejador);
    for (const [, cita] of texto.matchAll(/^mtllib\s+(.+?)\s*$/gm)) {
      const mtl = partes.get(baseDe(cita).toLowerCase());
      if (!mtl) { faltan.add(baseDe(cita)); continue; }
      const { MTLLoader } = await import('three/examples/jsm/loaders/MTLLoader.js');
      const materiales = new MTLLoader(manejador).parse(await (await bajar(mtl)).text(), '');
      materiales.preload();
      lector.setMaterials(materiales);
    }
    raiz = lector.parse(texto);
    // Sin su .mtl, three lo pinta de blanco.
    if ([...faltan].some((f) => extension(f) === 'mtl')) {
      for (const m of mallasDe(raiz).flatMap(materialesDe)) (m as unknown as { color: Color }).color.copy(GRIS);
    }
  } else if (ext === 'dae') {
    const { ColladaLoader } = await import('three/examples/jsm/loaders/ColladaLoader.js');
    const leido = new ColladaLoader(manejador).parse(await respuesta.text(), '');
    if (!leido) throw new Error('vacío');
    raiz = leido.scene;
    animaciones = raiz.animations;
  } else {
    const { GLTFLoader } = await import('three/examples/jsm/loaders/GLTFLoader.js');
    const leido = await new GLTFLoader(manejador).parseAsync(await respuesta.arrayBuffer(), '');
    raiz = leido.scene;
    animaciones = leido.animations;
  }
  manejador.itemEnd('modelo');
  await texturas;
  quitarVacias(raiz);
  return { raiz, animaciones: animaciones.filter((a) => a.duration > 0), escala, faltan: [...faltan] };
}

/** Una textura que no cargó dejaría el modelo negro: se quita y queda gris. */
function quitarVacias(raiz: Object3D) {
  for (const material of new Set(mallasDe(raiz).flatMap(materialesDe))) {
    const m = material as unknown as Record<string, unknown> & Material;
    for (const [clave, valor] of Object.entries(m)) {
      if (!(valor instanceof Texture) || valor.image) continue;
      valor.dispose();
      m[clave] = null;
      if (clave === 'map' && m.color instanceof Color) m.color.copy(GRIS);
      m.needsUpdate = true;
    }
  }
}

export function datosDe(raiz: Object3D): Datos {
  const mallas = mallasDe(raiz);
  const geometrias = mallas.map((m) => m.geometry as BufferGeometry);
  let huesos = 0;
  raiz.traverse((o) => { if ((o as { isBone?: boolean }).isBone) huesos++; });
  return {
    poligonos: geometrias.reduce((n, g) => n + (g.index ? g.index.count : g.attributes.position?.count ?? 0) / 3, 0),
    vertices: geometrias.reduce((n, g) => n + verticesDe(g), 0),
    huesos,
    materiales: new Set(mallas.flatMap(materialesDe)).size,
  };
}

/** Puntos distintos: los archivos repiten un vértice por cada cara o costura que lo usa. */
function verticesDe(g: BufferGeometry): number {
  const p = g.attributes.position;
  if (!p || p.count > 600_000) return p?.count ?? 0;
  const vistos = new Set<string>();
  for (let i = 0; i < p.count; i++) vistos.add(`${p.getX(i).toFixed(5)},${p.getY(i).toFixed(5)},${p.getZ(i).toFixed(5)}`);
  return vistos.size;
}

/** Suelta la memoria de la tarjeta de video: three no lo hace solo. */
export function soltar(raiz: Object3D, otros: Material[] = []) {
  const materiales = new Set(otros);
  const esqueletos = new Set<Skeleton>();
  raiz.traverse((o) => {
    if (o instanceof Mesh || o instanceof Points || (o as { isLine?: boolean }).isLine) {
      (o as Mesh).geometry.dispose();
      materialesDe(o as Mesh).forEach((m) => materiales.add(m));
    }
    if (o instanceof SkinnedMesh) esqueletos.add(o.skeleton);
  });
  esqueletos.forEach((e) => e.dispose());
  for (const m of materiales) {
    for (const t of Object.values(m)) {
      if (!(t instanceof Texture)) continue;
      const imagen = t.image as { src?: string; close?: () => void } | null;
      if (imagen?.src?.startsWith('blob:')) URL.revokeObjectURL(imagen.src);
      imagen?.close?.();
      t.dispose();
    }
    m.dispose();
  }
}
