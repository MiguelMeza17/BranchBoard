import { useEffect } from 'react';
import { useStore } from '../store/useStore';
import { enTauri } from './api';

/** Cada cuánto se mira si hay una versión nueva mientras la app está abierta (además de al abrirla). */
export const INTERVALO_ACTUALIZACION_MS = 60 * 60 * 1000;

/** Busca una versión nueva al abrir la app y cada hora. Solo avisa: no descarga ni instala nada. */
export function useAvisoActualizacion() {
  const revisarVersionNueva = useStore((s) => s.revisarVersionNueva);
  useEffect(() => {
    if (!enTauri()) return;
    void revisarVersionNueva();
    const timer = window.setInterval(() => void revisarVersionNueva(), INTERVALO_ACTUALIZACION_MS);
    return () => window.clearInterval(timer);
  }, [revisarVersionNueva]);
}
