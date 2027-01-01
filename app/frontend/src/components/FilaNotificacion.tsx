import { useEffect, useRef, useState, type PointerEvent, type ReactNode } from 'react';
import { Icono } from './Icono';

/** Cuánto hay que arrastrar para que pregunte si se elimina. */
const DISTANCIA = 80;
const SALIDA_MS = 200;

/**
 * Fila de la campana. Al arrastrarla a cualquiera de los dos lados se descubre un fondo rojo suave con la
 * caneca y pregunta si se elimina: se acepta con el botón o con Enter; Esc o un clic en otro lado la
 * devuelven a su sitio.
 */
export function FilaNotificacion({
  onClick,
  onEliminar,
  children,
}: {
  onClick: () => void;
  onEliminar: () => void;
  children: ReactNode;
}) {
  const [dx, setDx] = useState(0);
  const [estado, setEstado] = useState<'normal' | 'pregunta' | 'saliendo'>('normal');
  const [lado, setLado] = useState(1);
  const inicio = useRef<{ x: number; y: number } | null>(null);
  const arrastro = useRef(false);
  const aceptar = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (estado === 'pregunta') aceptar.current?.focus({ preventScroll: true });
  }, [estado]);

  const mover = (e: PointerEvent<HTMLDivElement>) => {
    if (!inicio.current) return;
    const x = e.clientX - inicio.current.x;
    if (!arrastro.current) {
      if (Math.abs(x) < 8 || Math.abs(x) < Math.abs(e.clientY - inicio.current.y)) return;
      arrastro.current = true;
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    if (x) setLado(Math.sign(x));
    setDx(x);
  };
  const soltar = (preguntar: boolean) => {
    inicio.current = null;
    setDx(0);
    if (preguntar) setEstado('pregunta');
  };
  const eliminar = () => {
    if (estado !== 'pregunta') return;
    setEstado('saliendo');
    setTimeout(onEliminar, SALIDA_MS);
  };

  const pregunta = estado !== 'normal';
  const pasaElLimite = Math.abs(dx) >= DISTANCIA;

  return (
    <div
      className="grid border-b border-border/60 transition-all ease-out"
      style={{
        transitionDuration: `${SALIDA_MS}ms`,
        gridTemplateRows: estado === 'saliendo' ? '0fr' : '1fr',
        opacity: estado === 'saliendo' ? 0 : 1,
      }}
    >
      <div className="relative min-h-0 overflow-hidden">
        {(pregunta || dx !== 0) && (
          <div
            className={`absolute inset-0 flex items-center gap-3 bg-red-500/10 px-4 text-red-300 ${
              !pregunta && lado < 0 ? 'justify-end' : ''
            }`}
          >
            <Icono
              nombre="papelera"
              sinColor
              className={`h-5 w-5 shrink-0 transition-transform duration-150 ${pregunta || pasaElLimite ? 'scale-125' : ''}`}
            />
            {pregunta && (
              <>
                <span className="min-w-0 flex-1 animate-fade-in text-sm font-medium text-text">¿Deseas eliminar esta notificación?</span>
                <button
                  ref={aceptar}
                  type="button"
                  className="btn btn-sm shrink-0 animate-fade-in border border-red-500/40 bg-red-500/10 text-red-300 outline-none hover:bg-red-500/20 focus-visible:ring-2 focus-visible:ring-red-500/30"
                  onClick={eliminar}
                  onBlur={() => setEstado((s) => (s === 'pregunta' ? 'normal' : s))}
                  onKeyDown={(e) => {
                    if (e.key === 'Escape') setEstado('normal');
                    // Dejar Enter apretado no elimina otra por accidente.
                    if (e.repeat) e.preventDefault();
                  }}
                >
                  Aceptar
                </button>
              </>
            )}
          </div>
        )}
        <div
          className="relative cursor-pointer select-none bg-surface"
          style={{
            touchAction: 'pan-y',
            transform: pregunta ? `translateX(${lado * 100}%)` : dx ? `translateX(${dx}px)` : undefined,
            transition: dx ? 'none' : 'transform 0.2s ease-out',
          }}
          onPointerDown={(e) => {
            if (e.button !== 0) return;
            arrastro.current = false;
            inicio.current = { x: e.clientX, y: e.clientY };
          }}
          onPointerMove={mover}
          onPointerUp={() => soltar(arrastro.current && pasaElLimite)}
          onPointerCancel={() => soltar(false)}
          onPointerLeave={() => {
            if (!arrastro.current) inicio.current = null;
          }}
          // El clic que llega al soltar un arrastre no abre la notificación.
          onClickCapture={(e) => {
            if (arrastro.current) e.stopPropagation();
            arrastro.current = false;
          }}
          onClick={onClick}
        >
          {children}
        </div>
      </div>
    </div>
  );
}
