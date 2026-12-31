import { useMemo, useState } from 'react';
import { Modal } from './Modal';
import { destinosPosibles, motivoNoMover } from '../lib/mover';
import { estadoMeta } from '../lib/ui';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';

const normal = (s: string) => s.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

// Apartado "Mover dentro de otra tarea" de la ventana de detalles (#330); si no se puede, el botón
// queda apagado y se explica por qué.
export function MoverTareaSeccion({ tarea, onMover }: { tarea: Tarea; onMover: () => void }) {
  const actor = useStore((s) => s.currentUser());
  const usuarios = useStore((s) => s.usuarios);
  const padre = useStore((s) => s.tareas.find((t) => t.id === tarea.tarea_padre_id));
  const motivo = motivoNoMover(actor, tarea, usuarios);
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <dt className="text-xs font-semibold text-muted">Mover dentro de otra tarea</dt>
        <button type="button" className="btn-outline btn-sm" disabled={!!motivo} title={motivo} onClick={onMover}>
          Mover
        </button>
      </div>
      <p className="mt-1.5 break-words text-[12px] text-muted">
        {motivo ? `${motivo}.` : padre ? `Ahora es subtarea de ${padre.titulo} (${padre.id}).` : 'Pasa a ser subtarea de la que elijas.'}
      </p>
    </div>
  );
}

export function MoverTareaModal({ tarea, onClose }: { tarea: Tarea; onClose: () => void }) {
  const tareas = useStore((s) => s.tareas);
  const moverDentroDe = useStore((s) => s.moverDentroDe);
  const [buscar, setBuscar] = useState('');
  const [elegidaId, setElegidaId] = useState<string | null>(null);
  const [moviendo, setMoviendo] = useState(false);

  const conHijas = useMemo(() => new Set(tareas.filter((t) => !t.eliminada).map((t) => t.tarea_padre_id)), [tareas]);
  const destinos = useMemo(
    // Primero las generales, que es donde casi siempre va.
    () => destinosPosibles(tarea, tareas).sort((a, b) => Number(conHijas.has(b.id)) - Number(conHijas.has(a.id))),
    [tarea, tareas, conHijas]
  );
  const visibles = destinos.filter((d) => normal(`${d.id} ${d.titulo}`).includes(normal(buscar.trim())));
  const elegida = destinos.find((d) => d.id === elegidaId);

  const mover = async () => {
    if (!elegida) return;
    setMoviendo(true);
    const ok = await moverDentroDe(tarea.id, elegida.id);
    setMoviendo(false);
    if (ok) onClose();
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="Mover dentro de otra tarea"
      subtitle={`${tarea.id} · ${tarea.titulo}`}
      footer={
        <>
          <button type="button" className="btn-ghost" onClick={onClose}>Cancelar</button>
          <button type="button" className="btn-primary" disabled={!elegida || moviendo} onClick={() => void mover()}>
            {moviendo ? 'Moviendo…' : 'Mover'}
          </button>
        </>
      }
    >
      <input
        className="input"
        autoFocus
        value={buscar}
        onChange={(e) => setBuscar(e.target.value)}
        placeholder="Buscar por nombre o número"
        aria-label="Buscar la tarea que la recibe"
      />
      <div role="radiogroup" aria-label="Tarea que la recibe" className="mt-3 max-h-[45vh] space-y-1.5 overflow-y-auto">
        {visibles.map((d) => (
          <button
            key={d.id}
            type="button"
            role="radio"
            aria-checked={d.id === elegidaId}
            onClick={() => setElegidaId(d.id)}
            className={`flex w-full items-center gap-2 rounded-lg border px-3 py-2 text-left text-sm transition ${
              d.id === elegidaId ? 'border-primary bg-primary-soft' : 'border-border bg-surface-2 hover:border-border-strong'
            }`}
          >
            <span className="shrink-0 font-mono text-[11px] text-faint">{d.id}</span>
            <span className="min-w-0 flex-1 break-words text-text">{d.titulo}</span>
            <span className="shrink-0 text-[11px] text-muted">
              {conHijas.has(d.id) ? 'General' : 'Individual'} · {estadoMeta[d.estado].label}
            </span>
          </button>
        ))}
        {visibles.length === 0 && (
          <p className="py-4 text-center text-sm text-muted">
            {destinos.length ? 'Ninguna tarea coincide con la búsqueda.' : 'No hay tareas que la puedan recibir.'}
          </p>
        )}
      </div>
      {elegida && !conHijas.has(elegida.id) && (
        <p className="mt-3 text-[12px] text-muted">
          {elegida.id} pasa a tener subtareas
          {elegida.rama_asociada ? ': sus envíos se harán en las ramas de ellas y ya no en la suya.' : '.'}
        </p>
      )}
    </Modal>
  );
}
