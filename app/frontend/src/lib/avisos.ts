import type { Notificacion, Tarea } from '../types';

/**
 * A dónde lleva una notificación de la campana. Manda cómo está la tarea **ahora**, no cuando llegó el
 * aviso: una ya aprobada no lleva a Pendientes. `null` si no hay a dónde ir (tarea borrada para siempre).
 */
export function rutaDeNotificacion(
  n: Pick<Notificacion, 'tipo' | 'tarea_id'>,
  tareas: Tarea[]
): { a: string; state?: { focusTareaId: string } } | null {
  if (!n.tarea_id) return n.tipo === 'accion_bd' ? { a: '/ajustes' } : n.tipo === 'mensaje' ? { a: '/chat' } : null;
  const t = tareas.find((x) => x.id === n.tarea_id);
  if (!t) return null;
  if (t.eliminada) return { a: '/papelera' };
  const state = { focusTareaId: t.id };
  if (t.pendiente_aprobacion || (n.tipo === 'edicion_pendiente' && t.edicion_pendiente)) return { a: '/pendientes', state };
  if ((n.tipo === 'tarea_a_revision' || n.tipo === 'revision_asignada') && t.estado === 'en revisión')
    return { a: '/revision', state };
  return { a: '/scrum', state };
}

/** Pantalla para el destino de un aviso (`avisos.rs`, `destino_valido`). */
export function rutaDeAviso(
  destino: string | null,
  tareas: Tarea[]
): { a: string; state?: { focusTareaId: string } } | null {
  if (!destino) return null;
  if (destino === 'inicio') return { a: '/scrum' };
  if (destino.startsWith('chat/')) {
    const id = destino.slice('chat/'.length);
    return { a: id === 'grupo' ? '/chat' : `/chat/${encodeURIComponent(id)}` };
  }
  if (destino.startsWith('tarea/')) {
    const id = destino.slice('tarea/'.length);
    const tarea = tareas.find((t) => t.id === id);
    if (!tarea) return { a: '/scrum' };
    if (tarea.eliminada) return { a: '/papelera' };
    return { a: '/scrum', state: { focusTareaId: id } };
  }
  return { a: `/${destino}` };
}
