import type { Tarea } from '../types';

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
