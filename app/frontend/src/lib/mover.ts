import type { Rol, Tarea, Usuario } from '../types';
import { MAX_NIVELES_RAMA } from './niveles';
import { esLiderOAdmin } from './permisos';

// Meter una tarea que ya existe dentro de otra (#330). Espejo de `validar_movimiento` en `tareas.rs`,
// que es quien de verdad lo hace cumplir.

const hijasDe = (id: string, tareas: Tarea[]) => tareas.filter((t) => t.tarea_padre_id === id && !t.eliminada);

/** Niveles que ocupa hacia abajo, contándose. */
const altura = (t: Tarea, tareas: Tarea[]): number =>
  1 + Math.max(0, ...hijasDe(t.id, tareas).map((h) => altura(h, tareas)));

/** Por qué no se puede mover, o `undefined` si se puede. */
export function motivoNoMover(actor: Usuario, tarea: Tarea, usuarios: Usuario[]): string | undefined {
  if (tarea.tipo === 'Sin definir') return 'Primero guarda los cambios de esta "En espera" creando su rama';
  if (tarea.estado !== 'por hacer') return 'Solo se puede mover en "Sin asignar" o "Por hacer"';
  const esSuyaPendiente = tarea.pendiente_aprobacion && tarea.creado_por.toLowerCase() === actor.email.toLowerCase();
  if (!esLiderOAdmin(actor.rol) && !esSuyaPendiente) return 'Solo un líder o un administrador puede moverla';
  const rolResponsable: Rol | undefined = usuarios.find((u) => u.email === tarea.asignado_a)?.rol;
  if (rolResponsable === 'Colaborador externo') {
    return 'Es de un colaborador externo, que solo puede tener tareas individuales';
  }
  return undefined;
}

/** Tareas que la pueden recibir: ni en revisión ni terminadas, fuera de su propio subárbol y con niveles libres. */
export function destinosPosibles(tarea: Tarea, tareas: Tarea[]): Tarea[] {
  const porId = new Map(tareas.map((t) => [t.id, t]));
  const alto = altura(tarea, tareas);
  return tareas.filter((d) => {
    if (d.eliminada || d.tipo === 'Sin definir' || d.id === tarea.tarea_padre_id) return false;
    if (d.estado === 'en revisión' || d.estado === 'terminada') return false;
    let ancestros = 0;
    for (let cur: Tarea | undefined = d; cur; cur = cur.tarea_padre_id ? porId.get(cur.tarea_padre_id) : undefined) {
      if (cur.id === tarea.id || cur.eliminada) return false;
      ancestros += 1;
    }
    // main y dev, los que quedan encima y lo que ella ocupa.
    return 2 + ancestros + alto <= MAX_NIVELES_RAMA;
  });
}
