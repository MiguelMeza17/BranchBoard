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
import { ConfirmLock } from './ConfirmLock';

const COLORES: Record<AlertaNivel, { texto: string; caja: string }> = {
  amarilla: { texto: 'text-yellow-300', caja: 'border-yellow-400/40 bg-yellow-400/10 text-yellow-200' },
  naranja: { texto: 'text-orange-400', caja: 'border-orange-500/50 bg-orange-500/15 text-orange-300' },
  roja: { texto: 'text-red-400', caja: 'border-red-500/60 bg-red-500/15 text-red-300' },
};

// Apartado "Crear subtarea" de la ventana de detalles: sale en todas las tareas; si no se puede, el
// botón queda apagado y se explica por qué.
export function CrearSubtareaSeccion({ tarea, onCrear }: { tarea: Tarea; onCrear: () => void }) {
  const tareas = useStore((s) => s.tareas);
  const motivo = motivoNoCrearSubtarea(tarea, tareas);
  const nivel = nivelDeRama(tarea, tareas);
  const conHijos = tareas.some((t) => t.tarea_padre_id === tarea.id && !t.eliminada);
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <dt className="text-xs font-semibold text-muted">
          Crear subtarea{' '}
          <span className={`font-normal ${COLORES[alertaDeNivel(nivel)].texto}`}>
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

/** Alerta antes de crear una subtarea, del color del nivel de su rama. Cerrarla no crea nada. */
export function ConfirmarSubtarea({
  open,
  padre,
  titulo,
  onClose,
  onConfirm,
}: {
  open: boolean;
  padre: Tarea;
  titulo: string;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const tareas = useStore((s) => s.tareas);
  const nivel = nivelDeRama(padre, tareas) + 1;
  const alerta = alertaDeNivel(nivel);
  return (
    <ConfirmLock
      open={open}
      onClose={onClose}
      onConfirm={() => onConfirm()}
      title="Crear subtarea"
      palabra="crear"
      confirmLabel="Crear subtarea"
      tone={alerta === 'roja' ? 'danger' : 'primary'}
      description={
        <div role="alert" data-alerta={alerta} className={`space-y-2 rounded-lg border px-3 py-2.5 ${COLORES[alerta].caja}`}>
          <p className="font-semibold">
            Será la rama {nivel} de {MAX_NIVELES_RAMA}
          </p>
          <p>
            Entre más lejos esté una rama de la rama principal, más posible es que se presenten conflictos al unirla.
          </p>
          <p className="break-words font-mono text-[12px]">{[...nombresDeRamas(padre, tareas), titulo].join(' → ')}</p>
          {nivel >= MAX_NIVELES_RAMA && <p>Es el último nivel: esta subtarea ya no podrá tener otras.</p>}
        </div>
      }
    />
  );
}
