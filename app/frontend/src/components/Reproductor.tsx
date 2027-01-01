import { useEffect, useRef, useState, type ReactNode } from 'react';
import { noSeReproduce, tiempo, type Fuente } from '../lib/recursos';
import { Icono } from './Icono';

// Un solo archivo suena a la vez en toda la app.
let sonando: HTMLMediaElement | null = null;
const CLAVE_VOLUMEN = 'bb-volumen';
const volumenGuardado = () => {
  const v = Number(localStorage.getItem(CLAVE_VOLUMEN) ?? '1');
  return v >= 0 && v <= 1 ? v : 1;
};

interface Props {
  fuente: Fuente;
  src: string | null;
  altura: number;
  /** Solo suena este pedazo (el recorte). */
  tramo?: { desde: number; hasta: number } | null;
  /** Reemplaza la barra de tiempo (la forma de onda). */
  barra?: (t: number, buscar: (s: number) => void) => ReactNode;
}

export function Reproductor({ fuente, src, altura, tramo, barra }: Props) {
  const medio = useRef<HTMLVideoElement>(null);
  const [suena, setSuena] = useState(false);
  const [t, setT] = useState(0);
  const [duracion, setDuracion] = useState(0);
  const [volumen, setVolumen] = useState(volumenGuardado);
  const [falla, setFalla] = useState(false);
  const [sinImagen, setSinImagen] = useState(false);
  const limite = useRef(tramo);
  limite.current = tramo;
  const sinSoporte = noSeReproduce(fuente.nombre);

  useEffect(() => {
    setSuena(false); setT(0); setDuracion(0); setFalla(false); setSinImagen(false);
    const m = medio.current;
    return () => {
      // Al cerrar se calla y suelta el archivo: en Windows, abierto no se podría reemplazar.
      if (!m) return;
      m.pause();
      if (sonando === m) sonando = null;
      m.removeAttribute('src');
      m.load();
    };
  }, [src]);
  useEffect(() => {
    if (medio.current) medio.current.volume = volumen;
  }, [volumen, src]);
  useEffect(() => {
    if (!suena) return;
    let id = 0;
    const paso = () => {
      const m = medio.current;
      if (!m) return;
      const l = limite.current;
      if (l && m.currentTime >= l.hasta) {
        m.pause();
        m.currentTime = l.desde;
      }
      setT(m.currentTime);
      id = requestAnimationFrame(paso);
    };
    id = requestAnimationFrame(paso);
    return () => cancelAnimationFrame(id);
  }, [suena]);

  const buscar = (s: number) => {
    if (medio.current) medio.current.currentTime = s;
    setT(s);
  };
  const alternar = () => {
    const m = medio.current;
    if (!m) return;
    if (!m.paused) return m.pause();
    if (tramo && (m.currentTime < tramo.desde || m.currentTime >= tramo.hasta - 0.02)) m.currentTime = tramo.desde;
    if (sonando && sonando !== m) sonando.pause();
    sonando = m;
    // Un archivo que no se puede abrir ya avisa por `onError`.
    void m.play().catch(() => undefined);
  };

  if (sinSoporte || falla) {
    return (
      <p className="flex items-start gap-2 p-3 text-xs text-amber-300">
        <Icono nombre="alerta" className="mt-0.5 h-3.5 w-3.5 shrink-0" sinColor />
        {sinSoporte
          ? `BranchBoard no puede reproducir .${fuente.nombre.split('.').pop()!.toLowerCase()}. Se puede guardar igual: Unity sí lo importa.`
          : 'No se pudo reproducir aquí: puede usar un códec que Windows no trae o estar dañado. Se puede guardar igual.'}
      </p>
    );
  }
  const video = fuente.clase === 'video';
  return (
    <div>
      <video
        key={src ?? ''}
        ref={medio}
        src={src ?? undefined}
        preload="metadata"
        playsInline
        className={video ? 'mx-auto block max-w-full bg-black' : 'hidden'}
        style={video ? { height: altura } : undefined}
        onClick={alternar}
        onPlay={() => setSuena(true)}
        onPause={() => setSuena(false)}
        onEnded={() => setSuena(false)}
        onLoadedMetadata={(e) => setSinImagen(video && !e.currentTarget.videoWidth)}
        onDurationChange={(e) => setDuracion(Number.isFinite(e.currentTarget.duration) ? e.currentTarget.duration : 0)}
        onSeeked={(e) => setT(e.currentTarget.currentTime)}
        onError={() => src && setFalla(true)}
      />
      {sinImagen && <p className="p-2 text-xs text-amber-300">Solo se oye: Windows no trae el códec de su imagen.</p>}
      {barra?.(t, buscar)}
      <div className="flex flex-wrap items-center gap-2 p-2 text-xs text-muted">
        <button type="button" className="btn-primary h-8 w-8 shrink-0 rounded-full p-0" disabled={!src} onClick={alternar}
          aria-label={suena ? 'Pausar' : tramo ? 'Escuchar el pedazo' : 'Reproducir'} title={suena ? 'Pausar' : tramo ? 'Escuchar el pedazo' : 'Reproducir'}>
          <svg viewBox="0 0 24 24" className="h-4 w-4" fill="currentColor" aria-hidden="true">
            <path d={suena ? 'M6 5h4v14H6zM14 5h4v14h-4z' : 'M8 5v14l11-7z'} />
          </svg>
        </button>
        <span className="shrink-0 tabular-nums">{tiempo(t)} / {tiempo(duracion)}</span>
        {barra ? <span className="flex-1" /> : (
          <input type="range" className="deslizador min-w-24 flex-1" aria-label="Tiempo" min={0} max={duracion || 1} step="any" value={Math.min(t, duracion || 1)}
            onChange={(e) => buscar(Number(e.target.value))} />
        )}
        <span className="flex shrink-0 items-center gap-1.5">
          <Icono nombre="altavoz" className="h-4 w-4" sinColor />
          <input type="range" className="deslizador w-16" aria-label="Volumen" min={0} max={1} step={0.05} value={volumen}
            onChange={(e) => { setVolumen(Number(e.target.value)); localStorage.setItem(CLAVE_VOLUMEN, e.target.value); }} />
        </span>
      </div>
    </div>
  );
}
