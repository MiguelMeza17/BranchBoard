import { useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useStore } from '../store/useStore';
import { motivoNoEliminarTarea } from '../lib/permisos';
import type { Tarea } from '../types';
import { ConfirmLock } from './ConfirmLock';
import { Icono } from './Icono';

export function EliminarTareaBoton({ tarea, onEliminada }: { tarea: Tarea; onEliminada?: () => void }) {
  const tareas = useStore(s => s.tareas);
  const usuario = useStore(s => s.currentUser());
  const eliminar = useStore(s => s.eliminarTarea);
  const motivo = motivoNoEliminarTarea(usuario, tarea, tareas);
  const [confirmar, setConfirmar] = useState(false);
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const enviando = useRef(false);
  const confirmarEliminacion = async () => {
    if (enviando.current || motivo) return;
    enviando.current = true;
    setOcupado(true);
    setError(null);
    try {
      if (await eliminar(tarea.id, '')) {
        setConfirmar(false);
        onEliminada?.();
      } else setError('No se pudo enviar la tarea a la Papelera. Revisa el aviso e inténtalo de nuevo.');
    } finally {
      enviando.current = false;
      setOcupado(false);
    }
  };
  return (
    <span className="inline-flex" title={motivo ?? 'Eliminar tarea'} tabIndex={motivo ? 0 : undefined}
      onClick={e => e.stopPropagation()}>
      <button type="button" className="btn-ghost btn-sm text-red-300 disabled:pointer-events-none disabled:opacity-40"
        disabled={!!motivo || ocupado} title={motivo ?? 'Eliminar tarea'}
        onClick={() => { setError(null); setConfirmar(true); }}>
        <Icono nombre="papelera" className="h-4 w-4" /> Eliminar tarea
      </button>
      {confirmar && createPortal(
        <ConfirmLock open onClose={() => setConfirmar(false)} onConfirm={() => void confirmarEliminacion()}
          title="Eliminar tarea" palabra="eliminar" confirmLabel="Enviar a Papelera" tone="danger"
          ocupado={ocupado} error={error}
          description={<>«{tarea.titulo}» se enviará a la Papelera junto con sus subtareas activas y dejará de aparecer en Pendientes y Revisión.</>} />,
        document.body
      )}
    </span>
  );
}
