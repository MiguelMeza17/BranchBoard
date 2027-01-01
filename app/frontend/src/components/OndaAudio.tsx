import { useRef, type PointerEvent } from 'react';
import { tiempo, type Onda } from '../lib/recursos';

const MINIMO = 0.1;
export interface Tramo { desde: number; hasta: number }

/** Forma de onda con las dos puntas del recorte. Sin recorte, las puntas están al comienzo y al final. */
export function OndaAudio({ onda, tramo, t, onBuscar, onTramo, antes }: {
  onda: Onda;
  tramo: Tramo | null;
  t: number;
  onBuscar: (s: number) => void;
  onTramo: (t: Tramo) => void;
  antes: () => void;
}) {
  const caja = useRef<HTMLDivElement>(null);
  const { duracion, picos } = onda;
  const { desde, hasta } = tramo ?? { desde: 0, hasta: duracion };
  const pct = (s: number) => `${(Math.min(s, duracion) / duracion) * 100}%`;
  const segundo = (e: PointerEvent) => {
    const r = caja.current!.getBoundingClientRect();
    return Math.min(duracion, Math.max(0, ((e.clientX - r.left) / r.width) * duracion));
  };
  const mover = (punta: keyof Tramo, s: number) =>
    onTramo(punta === 'desde' ? { desde: Math.max(0, Math.min(s, hasta - MINIMO)), hasta } : { desde, hasta: Math.min(duracion, Math.max(s, desde + MINIMO)) });

  const punta = (cual: keyof Tramo) => {
    const valor = cual === 'desde' ? desde : hasta;
    return (
      <div
        key={cual}
        role="slider"
        tabIndex={0}
        aria-label={cual === 'desde' ? 'Inicio del recorte' : 'Fin del recorte'}
        aria-valuemin={0}
        aria-valuemax={duracion}
        aria-valuenow={valor}
        aria-valuetext={tiempo(valor, true)}
        className="absolute inset-y-0 z-10 flex w-4 -translate-x-1/2 cursor-ew-resize touch-none justify-center outline-none focus-visible:ring-2 focus-visible:ring-primary"
        style={{ left: pct(valor) }}
        onPointerDown={(e) => { e.stopPropagation(); antes(); e.currentTarget.setPointerCapture(e.pointerId); }}
        onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && mover(cual, segundo(e))}
        onKeyDown={(e) => {
          const paso = e.key === 'ArrowLeft' ? -0.1 : e.key === 'ArrowRight' ? 0.1 : 0;
          if (!paso) return;
          e.preventDefault();
          antes();
          mover(cual, valor + paso);
        }}
      >
        <span className="h-full w-1 rounded bg-primary" />
        <span className="absolute top-1/2 h-6 w-2.5 -translate-y-1/2 rounded bg-primary" />
      </div>
    );
  };
  return (
    <div className="px-3 pt-3">
      <div ref={caja} className="relative h-24 select-none rounded-lg bg-surface-2" onPointerDown={(e) => onBuscar(segundo(e))}>
        <svg viewBox={`0 0 ${picos.length} 100`} preserveAspectRatio="none" className="h-full w-full text-primary" aria-hidden="true">
          <path d={picos.map((p, i) => `M${i + 0.5} ${50 - Math.max(1, p * 46)}V${50 + Math.max(1, p * 46)}`).join('')} stroke="currentColor" strokeWidth="0.7" />
        </svg>
        <div className="absolute inset-y-0 left-0 rounded-l-lg bg-bg/75" style={{ width: pct(desde) }} />
        <div className="absolute inset-y-0 right-0 rounded-r-lg bg-bg/75" style={{ left: pct(hasta) }} />
        <div className="pointer-events-none absolute inset-y-0 w-px bg-text" style={{ left: pct(t) }} />
        {punta('desde')}
        {punta('hasta')}
      </div>
    </div>
  );
}
