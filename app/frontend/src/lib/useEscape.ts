import { useEffect, useRef } from 'react';

/** Escape cierra solo la ventana de encima, no también la que está detrás. */
export function useEscape(cerrar: () => void) {
  const fn = useRef(cerrar);
  fn.current = cerrar;
  useEffect(() => {
    const alPulsar = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.stopPropagation();
      fn.current();
    };
    window.addEventListener('keydown', alPulsar, { capture: true });
    return () => window.removeEventListener('keydown', alPulsar, { capture: true });
  }, []);
}
