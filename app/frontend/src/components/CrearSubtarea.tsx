import { useStore } from '../store/useStore';
import type { Tarea } from '../types';
import {
  MAX_NIVELES_RAMA,
  alertaDeNivel,
  motivoNoCrearSubtarea,
  nivelDeRama,
  nombresDeRamas,
  type AlertaNivel,
} from '../lib/niveles';

/** Colores de cada alerta: el texto y el botón "Crear tarea". */
export const COLORES_ALERTA: Record<AlertaNivel, { texto: string; boton: string }> = {
  amarilla: { texto: 'text-yellow-300', boton: 'bg-yellow-400 text-black hover:bg-yellow-300' },
  naranja: { texto: 'text-orange-400', boton: 'bg-orange-500 text-black hover:bg-orange-400' },
  roja: { texto: 'text-red-400', boton: 'bg-red-600 text-white hover:bg-red-500' },
};

// Apartado "Crear subtarea" de la ventana de detalles: sale en todas las tareas; si no se puede, el
// botón queda apagado y se explica por qué.
export function CrearSubtareaSeccion({ tarea, onCrear }: { tarea: Tarea; onCrear: () => void }) {
  const tareas = useStore((s) => s.tareas);
  const motivo = motivoNoCrearSubtarea(tarea, tareas);
  const nivel = nivelDeRama(tarea, tareas);
  const alerta = alertaDeNivel(nivel);
  const conHijos = tareas.some((t) => t.tarea_padre_id === tarea.id && !t.eliminada);
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <dt className="text-xs font-semibold text-muted">
          Crear subtarea{' '}
          <span className={`font-normal ${alerta ? COLORES_ALERTA[alerta].texto : 'text-faint'}`}>
            · rama {nivel} de {MAX_NIVELES_RAMA}
          </span>
        </dt>
        <button type="button" className="btn-outline btn-sm" disabled={!!motivo} title={motivo} onClick={onCrear}>
          + Crear subtarea
        </button>
      </div>
      <p className="mt-1.5 break-words font-mono text-[11px] text-faint">{nombresDeRamas(tarea, tareas).join(' → ')}</p>
      {motivo ? (
        <p className="mt-1.5 text-[12px] text-muted">{motivo}.</p>
      ) : (
        !conHijos && (
          <p className="mt-1.5 text-[12px] text-muted">
            {!tarea.tarea_padre_id && 'Con su primera subtarea pasa de tarea individual a tarea general. '}
            {tarea.rama_asociada && 'Los check-ins se harán en las ramas de sus subtareas y ya no en esta.'}
          </p>
        )
      )}
    </div>
  );
}
