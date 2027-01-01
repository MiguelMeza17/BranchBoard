import { useEffect, type ReactNode, type RefObject } from 'react';
import { ControlButton, Controls, type ReactFlowInstance } from 'reactflow';

// Acercar y alejar con React Flow, igual en Branches y en el visor de imágenes. El pellizco del
// trackpad usa 2^(FUERZA_ZOOM * delta) y los botones +/- un paso de 1.2^FUERZA_ZOOM.
const FUERZA_ZOOM = 1.5;

/**
 * Zoom con más fuerza: el pellizco (en Chrome/Edge llega como rueda con ctrlKey) se intercepta en el
 * panel antes de que llegue a React Flow y se aplica con FUERZA_ZOOM, centrado en el cursor. Hace falta
 * un listener nativo no pasivo para poder cancelar el gesto. `clave`: cambia cuando se vuelve a montar.
 */
export function usePellizco(
  panel: RefObject<HTMLElement>,
  rf: ReactFlowInstance | null,
  { min, max }: { min: number; max: number },
  clave?: unknown,
) {
  useEffect(() => {
    const el = panel.current;
    if (!el || !rf) return;
    const alPellizcar = (e: WheelEvent) => {
      if (!e.ctrlKey) return; // sin ctrl es desplazamiento: lo maneja React Flow
      e.preventDefault();
      e.stopPropagation();
      const factor = e.ctrlKey && navigator.platform.toUpperCase().includes('MAC') ? 10 : 1;
      const delta = -e.deltaY * (e.deltaMode === 1 ? 0.05 : e.deltaMode ? 1 : 0.002) * factor;
      const { x, y, zoom } = rf.getViewport();
      const nuevo = Math.min(max, Math.max(min, zoom * 2 ** (FUERZA_ZOOM * delta)));
      const caja = el.getBoundingClientRect();
      const px = e.clientX - caja.left;
      const py = e.clientY - caja.top;
      rf.setViewport({ x: px - ((px - x) * nuevo) / zoom, y: py - ((py - y) * nuevo) / zoom, zoom: nuevo });
    };
    el.addEventListener('wheel', alPellizcar, { capture: true, passive: false });
    return () => el.removeEventListener('wheel', alPellizcar, { capture: true });
  }, [panel, rf, min, max, clave]);
}

/** Botones propios (+, -, ajustar) para que +/- usen FUERZA_ZOOM y el orden se mantenga. */
export function BotonesZoom({ rf, min, max, children }: { rf: ReactFlowInstance | null; min: number; max: number; children?: ReactNode }) {
  return (
    <Controls showInteractive={false} showZoom={false} showFitView={false}>
      <ControlButton onClick={() => rf?.zoomTo(Math.min(max, rf.getZoom() * 1.2 ** FUERZA_ZOOM), { duration: 150 })} title="Acercar" aria-label="Acercar">
        <span className="text-base leading-none">+</span>
      </ControlButton>
      <ControlButton onClick={() => rf?.zoomTo(Math.max(min, rf.getZoom() / 1.2 ** FUERZA_ZOOM), { duration: 150 })} title="Alejar" aria-label="Alejar">
        <span className="text-base leading-none">−</span>
      </ControlButton>
      <ControlButton onClick={() => rf?.fitView({ duration: 200 })} title="Ajustar vista" aria-label="Ajustar vista">
        <svg viewBox="0 0 32 30" aria-hidden="true">
          <path d="M3.692 4.63c0-.53.4-.938.939-.938h5.215V0H4.708C2.13 0 0 2.054 0 4.63v5.216h3.692V4.631zM27.354 0h-5.2v3.692h5.17c.53 0 .984.4.984.939v5.215H32V4.631A4.624 4.624 0 0027.354 0zm.954 24.83c0 .532-.4.94-.939.94h-5.215v3.768h5.215c2.577 0 4.631-2.13 4.631-4.707v-5.139h-3.692v5.139zm-23.677.94c-.531 0-.939-.4-.939-.94v-5.138H0v5.139c0 2.577 2.13 4.707 4.708 4.707h5.138V25.77H4.631z" />
        </svg>
      </ControlButton>
      {children}
    </Controls>
  );
}
