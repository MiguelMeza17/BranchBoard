import { lazy, Suspense, useEffect, useState } from 'react';
import { api, mensajeDeError } from '../lib/api';
import { extension, IMAGEN_DIRECTA, noSeReproduce, tamanoLegible, type Fuente } from '../lib/recursos';
import { Icono } from './Icono';
import { Reproductor } from './Reproductor';
import { VisorCodigo } from './VisorCodigo';
import { VisorImagen } from './VisorImagen';

// three.js pesa: se carga solo al abrir un modelo.
const Visor3D = lazy(() => import('./Visor3D'));
// Por encima del primero se pregunta antes; por encima del segundo no se abre (`MAX_MODELO_VISTO`).
const MODELO_PESADO = 60 * 1024 * 1024;
const MODELO_ENORME = 250 * 1024 * 1024;

function VistaModelo({ fuente, junto, altura }: { fuente: Fuente; junto: Fuente[]; altura: number }) {
  const ext = extension(fuente.nombre);
  const [igual, setIgual] = useState(false);
  if (ext === 'mtl') return <p className="p-3 text-xs text-muted">Son los materiales de un .obj: se ven al abrir el .obj.</p>;
  if (ext === 'blend') return <NoSePuedeVer texto="BranchBoard no puede mostrar .blend: para verlo aquí, expórtalo como .fbx. Se puede guardar igual; Unity lo abre solo si el equipo tiene Blender." />;
  if (fuente.tamano > MODELO_ENORME) return <NoSePuedeVer texto={`Pesa ${tamanoLegible(fuente.tamano)}: es demasiado para verlo aquí. Se puede guardar igual.`} />;
  if (fuente.tamano > MODELO_PESADO && !igual) {
    return (
      <div className="flex flex-wrap items-center gap-2 pr-3">
        <div className="min-w-0 flex-1"><NoSePuedeVer texto={`Pesa ${tamanoLegible(fuente.tamano)}: la app puede quedarse quieta unos segundos al abrirlo.`} /></div>
        <button type="button" className="btn-outline btn-sm" onClick={() => setIgual(true)}>Verlo igual</button>
      </div>
    );
  }
  return (
    <>
      {(ext === 'glb' || ext === 'gltf') && <NoSePuedeVer texto={`Unity no abre .${ext} por sí solo: el proyecto necesita un paquete como glTFast. Con .fbx no hace falta.`} />}
      <Suspense fallback={<p role="status" className="p-4 text-xs text-muted">Abriendo modelo…</p>}>
        <Visor3D fuente={fuente} junto={junto} altura={altura} />
      </Suspense>
    </>
  );
}

/** Dirección del archivo para el navegador, o el error. */
export function useUrl(f: Fuente) {
  const [estado, setEstado] = useState<{ url: string | null; error: string | null }>({ url: null, error: null });
  const nada = f.clase === 'script' || f.clase === 'modelo' || noSeReproduce(f.nombre);
  useEffect(() => {
    let vivo = true;
    setEstado({ url: null, error: null });
    if (nada) return;
    const pedido = f.clase === 'imagen' && !IMAGEN_DIRECTA.includes(extension(f.nombre))
      ? api.miniaturaRecurso(f.ruta, 2048, f.delEquipo)
      : api.urlParaVer(f.ruta, f.delEquipo).then((u) => (u.startsWith('blob:') ? u : `${u}?v=${f.version}`));
    pedido
      .then((url) => vivo && setEstado({ url, error: url ? null : `BranchBoard no puede mostrar .${extension(f.nombre)}. Se puede guardar igual.` }))
      .catch((e) => vivo && setEstado({ url: null, error: mensajeDeError(e) }));
    return () => { vivo = false; };
  }, [f.ruta, f.delEquipo, f.version, f.clase, f.nombre, nada]);
  return { ...estado, falla: () => setEstado({ url: null, error: 'No se pudo mostrar la imagen: puede estar dañada.' }) };
}

export function NoSePuedeVer({ texto }: { texto: string }) {
  return (
    <p className="flex items-start gap-2 p-3 text-xs text-amber-300">
      <Icono nombre="alerta" className="mt-0.5 h-3.5 w-3.5 shrink-0" sinColor />{texto}
    </p>
  );
}

/** Muestra cualquier archivo que se puede asignar, sin cambiarlo. `junto`: lo demás que se asigna con él. */
export function VistaRecurso({ fuente, altura, junto = [] }: { fuente: Fuente; altura: number; junto?: Fuente[] }) {
  const { url, error, falla } = useUrl(fuente);
  if (error) return <NoSePuedeVer texto={error} />;
  if (fuente.clase === 'script') return <VisorCodigo fuente={fuente} altura={altura} />;
  if (fuente.clase === 'modelo') return <VistaModelo key={fuente.ruta} fuente={fuente} junto={junto} altura={altura} />;
  if (fuente.clase === 'imagen') {
    return url ? <VisorImagen src={url} altura={altura} onError={falla} /> : <p role="status" className="p-4 text-xs text-muted">Cargando imagen…</p>;
  }
  return <Reproductor fuente={fuente} src={url} altura={altura} />;
}
