import type { Tarea } from '../types';

// Profundidad de las ramas, contada como cadena desde `main` (igual que `MAX_NIVELES` en `ramas.rs` y
// `validar_padre` en `tareas.rs`, que son los que de verdad la hacen cumplir):
// main (1) → dev (2) → tarea (3) → subtarea (4) → … → (8).
export const MAX_NIVELES_RAMA = 8;

export type AlertaNivel = 'amarilla' | 'naranja' | 'roja';

/** Alerta según el nivel de la rama: hasta 3 ninguna, 4 amarilla, 5 y 6 naranja, 7 y 8 roja. */
export const alertaDeNivel = (nivel: number): AlertaNivel | null =>
  nivel >= 7 ? 'roja' : nivel >= 5 ? 'naranja' : nivel === 4 ? 'amarilla' : null;

/** De la tarea general hasta `tarea`, incluida. */
function cadena(tarea: Tarea, tareas: Tarea[]): Tarea[] {
  const lista = [tarea];
  const vistas = new Set([tarea.id]);
  let padreId = tarea.tarea_padre_id;
  while (padreId && !vistas.has(padreId)) {
    vistas.add(padreId);
    const padre = tareas.find((t) => t.id === padreId);
    if (!padre) break;
    lista.unshift(padre);
    padreId = padre.tarea_padre_id;
  }
  return lista;
}

/** Nivel de la rama de una tarea, la tenga ya o no. */
export function nivelDeRama(tarea: Tarea, tareas: Tarea[]): number {
  const porRama = tarea.rama_asociada?.split('/').filter(Boolean).length ?? 0;
  return Math.max(2 + cadena(tarea, tareas).length, porRama);
}

/** `['main', 'dev', 'T-101-combate', 'T-101-1-arma']`; una tarea sin rama sale con su título. */
export function nombresDeRamas(tarea: Tarea, tareas: Tarea[]): string[] {
  return ['main', 'dev', ...cadena(tarea, tareas).map((t) => t.rama_asociada?.split('/').pop() || t.titulo)];
}

/** Por qué no se puede crear una subtarea de `padre` (no depende del rol), o `undefined` si se puede. */
export function motivoNoCrearSubtarea(padre: Tarea, tareas: Tarea[]): string | undefined {
  if (padre.tipo === 'Sin definir') return 'Primero guarda los cambios de esta "En espera" creando su rama';
  if (nivelDeRama(padre, tareas) >= MAX_NIVELES_RAMA) {
    return `Esta tarea ya está en el último nivel: se permiten máximo ${MAX_NIVELES_RAMA} ramas seguidas, contando main y dev`;
  }
  return undefined;
}
