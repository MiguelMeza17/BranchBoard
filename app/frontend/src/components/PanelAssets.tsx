import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { api, mensajeDeError } from '../lib/api';
import {
  avisoDeClase, extension, fuenteDeAssets, nombreFinal, NOMBRE_CLASE, tamanoLegible,
  type Borrador, type Clase, type ElementoAssets, type ListaAssets,
} from '../lib/recursos';
import { useEscape } from '../lib/useEscape';
import { Icono } from './Icono';
import { Modal } from './Modal';
import { VistaRecurso } from './VistaRecurso';

const RAIZ = 'Assets';
const CLAVE_TAMANO = 'bb-tamano-assets';
const TAMANO = { min: 64, max: 220 };
const acotar = (n: number) => Math.min(TAMANO.max, Math.max(TAMANO.min, n));
const carpetaDe = (ruta: string) => ruta.slice(0, ruta.lastIndexOf('/'));

// La carpeta de la última vez: lo normal es guardar varios archivos en el mismo sitio.
let ultimaCarpeta = RAIZ;

// ── Miniaturas: se piden al aparecer en pantalla y pocas a la vez, para no frenar la app. ──
const hechas = new Map<string, string | null>();
const cola: (() => Promise<void>)[] = [];
let pidiendo = 0;
function seguir() {
  while (pidiendo < 4 && cola.length) {
    pidiendo++;
    void cola.shift()!().finally(() => { pidiendo--; seguir(); });
  }
}

function Miniatura({ e }: { e: ElementoAssets }) {
  const clave = `${e.ruta}?${e.modificado}`;
  const caja = useRef<HTMLSpanElement>(null);
  const [src, setSrc] = useState<string | null>(hechas.get(clave) ?? null);
  useEffect(() => {
    setSrc(hechas.get(clave) ?? null);
    if (e.clase !== 'imagen' || hechas.has(clave) || !caja.current) return;
    let vivo = true;
    const mira = new IntersectionObserver(([v]) => {
      if (!v.isIntersecting) return;
      mira.disconnect();
      cola.push(async () => {
        if (!vivo) return;
        const url = await api.miniaturaRecurso(e.ruta, 256, false).catch(() => null);
        if (hechas.size > 600) hechas.clear();
        hechas.set(clave, url);
        if (vivo) setSrc(url);
      });
      seguir();
    });
    mira.observe(caja.current);
    return () => { vivo = false; mira.disconnect(); };
  }, [clave, e.clase, e.ruta]);
  return (
    <span ref={caja} className="relative grid min-h-0 w-full flex-1 place-items-center">
      {src ? <img src={src} alt="" className="cuadricula absolute inset-0 m-auto max-h-full max-w-full rounded" draggable={false} />
        : <Icono nombre={e.es_carpeta ? 'carpeta' : e.clase ? NOMBRE_CLASE[e.clase].icono : 'documento'} className="h-3/5 w-3/5" />}
    </span>
  );
}

/** ¿En qué lugar de Assets se guarda? Explorador de las carpetas reales del proyecto. */
export function PanelAssets({ tareaId, borrador, faltan, clases, onGuardado, onClose }: {
  tareaId: string;
  borrador: Borrador;
  /** Cuántos archivos quedan después de este. */
  faltan: number;
  clases: Clase[];
  onGuardado: (ruta: string) => void;
  onClose: () => void;
}) {
  const [carpeta, setCarpeta] = useState(ultimaCarpeta);
  const [texto, setTexto] = useState('');
  const [lista, setLista] = useState<ListaAssets | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tamano, setTamano] = useState(() => acotar(Number(localStorage.getItem(CLAVE_TAMANO)) || 112));
  const [elegido, setElegido] = useState<ElementoAssets | null>(null);
  const [nombre, setNombre] = useState(nombreFinal(borrador));
  const [choque, setChoque] = useState<{ ruta: string; sugerido: string } | null>(null);
  const [guardando, setGuardando] = useState(false);
  const [clasesCs, setClasesCs] = useState<string[]>([]);
  const [vez, setVez] = useState(0);
  const rejilla = useRef<HTMLDivElement>(null);
  const cerrar = () => { if (!guardando) onClose(); };
  useEscape(cerrar);

  const { origen, clase } = borrador.archivo;
  const inicial = nombreFinal(borrador);
  useEffect(() => {
    setNombre(inicial); setChoque(null); setError(null); setClasesCs([]);
    let vivo = true;
    if (clase === 'script') {
      void (borrador.texto === null ? api.leerScript(origen, true).then((d) => d.clases) : extension(inicial) === 'cs' ? api.clasesDeScript(borrador.texto) : Promise.resolve([]))
        .then((c) => vivo && setClasesCs(c)).catch(() => undefined);
    }
    return () => { vivo = false; };
  }, [origen, inicial, clase, borrador.texto]);

  const buscado = texto.trim();
  useEffect(() => {
    let vivo = true;
    setLista(null);
    const espera = setTimeout(() => {
      (buscado ? api.buscarAssets(buscado, clases) : api.listarAssets(carpeta))
        .then((l) => vivo && setLista(l))
        .catch((e) => {
          if (!vivo) return;
          // La carpeta de la última vez puede no existir en esta rama.
          if (!buscado && carpeta !== RAIZ) { ultimaCarpeta = RAIZ; setCarpeta(RAIZ); return; }
          setLista({ elementos: [], recortada: false });
          setError(mensajeDeError(e));
        });
    }, buscado ? 250 : 0);
    return () => { vivo = false; clearTimeout(espera); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [carpeta, buscado, vez]);

  useEffect(() => localStorage.setItem(CLAVE_TAMANO, String(tamano)), [tamano]);
  // Ctrl + rueda cambia el tamaño, como en el explorador de Windows.
  useEffect(() => {
    const el = rejilla.current;
    if (!el) return;
    const girar = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      setTamano((t) => acotar(t - Math.sign(e.deltaY) * 12));
    };
    el.addEventListener('wheel', girar, { passive: false });
    return () => el.removeEventListener('wheel', girar);
  }, []);

  const ir = (ruta: string) => { setCarpeta(ruta); setTexto(''); setElegido(null); setChoque(null); setError(null); };
  const tocar = (e: ElementoAssets) => {
    if (e.es_carpeta) return ir(e.ruta);
    setElegido(e.clase ? e : null);
    // Guardar "en ese mismo sitio": la carpeta del archivo encontrado.
    if (carpetaDe(e.ruta) !== carpeta) { setCarpeta(carpetaDe(e.ruta)); setChoque(null); }
  };
  const guardar = async (opciones: { nombre?: string; reemplazar?: boolean } = {}) => {
    const final = opciones.nombre ?? nombre;
    setNombre(final); setGuardando(true); setError(null);
    try {
      const r = await api.asignarRecurso({
        tarea_id: tareaId, origen, carpeta, nombre: final, reemplazar: !!opciones.reemplazar, recorte: borrador.recorte, texto: borrador.texto,
      });
      if (r.estado === 'existe') setChoque(r);
      else { ultimaCarpeta = carpeta; setChoque(null); setVez((n) => n + 1); onGuardado(r.ruta); }
    } catch (e) {
      setError(mensajeDeError(e));
    } finally {
      setGuardando(false);
    }
  };

  const migas = carpeta.split('/');
  const ext = extension(inicial);
  const base = nombre.slice(0, -(ext.length + 1));
  const avisoClase = avisoDeClase(nombre, clasesCs);
  return createPortal(
    <Modal
      open
      onClose={cerrar}
      title="¿En qué lugar de Assets quieres guardarlo?"
      subtitle={`${borrador.archivo.nombre}${borrador.recorte ? ' (recortado)' : borrador.texto !== null ? ' (editado)' : ''}${faltan ? ` · ${faltan === 1 ? 'queda 1 más' : `quedan ${faltan} más`}` : ''}`}
      size="xl"
      footer={
        <div className="flex w-full flex-wrap items-center justify-end gap-2">
          <label className="flex min-w-48 flex-1 items-center gap-2 text-xs text-muted">
            <span className="shrink-0">Nombre</span>
            <input className="input min-w-0 flex-1 py-1.5 text-sm" value={base} disabled={guardando}
              onChange={(e) => { setNombre(`${e.target.value}.${ext}`); setChoque(null); }} />
            <span className="shrink-0 font-mono">.{ext}</span>
          </label>
          <button type="button" className="btn-ghost btn-sm" disabled={guardando} onClick={cerrar}>Cancelar</button>
          <button type="button" className="btn-primary btn-sm" disabled={guardando || !!choque || !base.trim()} onClick={() => void guardar()}>
            {guardando ? 'Guardando…' : 'Guardar aquí'}
          </button>
        </div>
      }
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <label className="relative min-w-48 flex-1">
            <Icono nombre="buscar" className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2" />
            <input className="input pl-9" placeholder={`Buscar carpetas o ${NOMBRE_CLASE[clases[0]].varios}`} aria-label="Buscar en Assets" value={texto} onChange={(e) => setTexto(e.target.value)} />
          </label>
          <span className="flex items-center gap-2">
            <Icono nombre="cuadrosPequenos" className="h-4 w-4" />
            <input type="range" className="deslizador w-28" aria-label="Tamaño de los elementos" {...TAMANO} value={tamano} onChange={(e) => setTamano(Number(e.target.value))} />
            <Icono nombre="cuadros" className="h-4 w-4" />
          </span>
        </div>
        <nav aria-label="Carpeta" className="flex flex-wrap items-center gap-1 text-xs text-muted">
          <span>Se guarda en</span>
          {migas.map((m, i) => (
            <span key={i} className="flex items-center gap-1">
              {i > 0 && <span className="text-faint">/</span>}
              <button type="button" className={`rounded px-1.5 py-0.5 hover:bg-surface-3 hover:text-text ${i === migas.length - 1 ? 'font-semibold text-text' : ''}`} onClick={() => ir(migas.slice(0, i + 1).join('/'))}>{m}</button>
            </span>
          ))}
        </nav>
        <div ref={rejilla} className="h-[38vh] overflow-y-auto rounded-xl border border-border bg-surface p-2">
          {!lista ? <p role="status" className="p-3 text-xs text-muted">{buscado ? 'Buscando…' : 'Abriendo carpeta…'}</p>
            : !lista.elementos.length ? <p className="p-3 text-xs text-muted">{buscado ? `Nada se llama "${buscado}".` : 'Esta carpeta está vacía. Puedes guardar aquí.'}</p>
            : (
              <ul className="grid gap-1" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(min(100%, ${tamano}px), 1fr))` }}>
                {lista.elementos.map((e) => (
                  <li key={e.ruta}>
                    <button type="button" onClick={() => tocar(e)} aria-pressed={e.es_carpeta ? undefined : elegido?.ruta === e.ruta}
                      title={`${e.ruta}${e.es_carpeta ? '' : `\n${tamanoLegible(e.tamano)}`}`}
                      className={`flex w-full flex-col items-center gap-1 rounded-lg border p-1.5 text-center transition hover:bg-surface-2 ${
                        choque?.ruta === e.ruta ? 'border-warn' : elegido?.ruta === e.ruta ? 'border-primary bg-primary-soft' : 'border-transparent'}`}
                      style={{ height: tamano + (buscado ? 30 : 14) }}>
                      <Miniatura e={e} />
                      <span className={`w-full shrink-0 truncate text-[11px] ${e.es_carpeta ? 'font-medium text-text' : 'text-muted'}`}>{e.nombre}</span>
                      {buscado && <span className="w-full shrink-0 truncate text-[10px] text-faint">{carpetaDe(e.ruta)}</span>}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          {lista?.recortada && <p className="p-2 text-xs text-amber-300">{buscado ? 'Hay más resultados: escribe un nombre más preciso.' : 'Esta carpeta tiene más archivos de los que se muestran: usa el buscador.'}</p>}
        </div>
        {choque && (
          <div role="alert" className="flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-xs">
            <span className="min-w-0 flex-1 basis-56 text-text">Ya existe <b className="break-all">{choque.ruta}</b>. ¿Qué hacemos?</span>
            <button type="button" className="btn-danger btn-sm" disabled={guardando} onClick={() => void guardar({ reemplazar: true })}>Reemplazar</button>
            <button type="button" className="btn-primary btn-sm" disabled={guardando} onClick={() => void guardar({ nombre: choque.sugerido })}>Guardar como {choque.sugerido}</button>
            <button type="button" className="btn-ghost btn-sm" disabled={guardando} onClick={() => setChoque(null)}>Cancelar</button>
          </div>
        )}
        {avisoClase && <p className="text-xs text-amber-300">{avisoClase}</p>}
        {error && <p role="alert" className="rounded-lg border border-danger/40 bg-danger/10 p-3 text-xs text-red-300">{error}</p>}
        {elegido && !choque && (
          <div className="overflow-hidden rounded-xl border border-border">
            <div className="flex items-center gap-2 border-b border-border px-3 py-1.5 text-xs">
              <span className="min-w-0 flex-1 truncate text-muted">Ya está en Assets: <b className="text-text">{elegido.nombre}</b> · {tamanoLegible(elegido.tamano)}</span>
              <button type="button" className="btn-ghost h-6 w-6 p-0" aria-label="Cerrar vista" onClick={() => setElegido(null)}><Icono nombre="x" className="h-3.5 w-3.5" sinColor /></button>
            </div>
            <VistaRecurso fuente={fuenteDeAssets(elegido)} altura={200} />
          </div>
        )}
      </div>
    </Modal>,
    document.body,
  );
}
