import type { EstadoTarea, Tarea, TipoTarea } from '../types';

// Column / state visual language for the Scrum board and badges.
export const estadoMeta: Record<
  EstadoTarea,
  { label: string; dot: string; text: string; bg: string; border: string; accent: string }
> = {
  'por hacer': {
    label: 'Por hacer',
    dot: 'var(--t-gris)',
    text: 'text-slate-300',
    bg: 'bg-slate-500/10',
    border: 'border-slate-500/30',
    accent: 'var(--t-gris)',
  },
  'en producción': {
    label: 'En producción',
    dot: 'var(--t-ambar)',
    text: 'text-amber-300',
    bg: 'bg-amber-500/10',
    border: 'border-amber-500/30',
    accent: 'var(--t-ambar)',
  },
  'en revisión': {
    label: 'En revisión',
    dot: 'var(--t-morado)',
    text: 'text-purple-300',
    bg: 'bg-purple-500/10',
    border: 'border-purple-500/30',
    accent: 'var(--t-morado)',
  },
  terminada: {
    label: 'Terminada',
    dot: 'var(--t-verde)',
    text: 'text-green-300',
    bg: 'bg-green-500/10',
    border: 'border-green-500/30',
    accent: 'var(--t-verde)',
  },
};

// 9 task-type categorical palette (distinct hues, dark-friendly).
export const tipoMeta: Record<TipoTarea, { color: string; icono: string }> = {
  Scripting: { color: 'var(--t-azul)', icono: 'codigo' },
  'Modelado 3D': { color: 'var(--t-rosa)', icono: 'cubo' },
  'Modelado 2D': { color: 'var(--t-violeta)', icono: 'capas' },
  Animación: { color: 'var(--t-naranja)', icono: 'animacion' },
  Imagen: { color: 'var(--t-esmeralda)', icono: 'pincel' },
  'UI/Interfaz': { color: 'var(--t-cian)', icono: 'pieza' },
  Audio: { color: 'var(--t-amarillo)', icono: 'altavoz' },
  Música: { color: 'var(--t-lima)', icono: 'musica' },
  Video: { color: 'var(--t-rojo)', icono: 'video' },
  Testing: { color: 'var(--t-coral)', icono: 'bicho' },
  Corrección: { color: 'var(--t-ambar)', icono: 'herramienta' },
  Ajustes: { color: 'var(--t-pizarra)', icono: 'ajustes' },
  'Sin definir': { color: 'rgb(var(--c-faint))', icono: 'pregunta' },
};

export function iniciales(nombre: string, apellido?: string): string {
  const a = nombre?.[0] ?? '?';
  const b = apellido?.[0] ?? '';
  return (a + b).toUpperCase();
}

// Deterministic avatar color from an email.
export function avatarColor(email: string): string {
  const palette = ['#6366f1', 'var(--t-turquesa)', 'var(--t-rosa)', 'var(--t-ambar)', 'var(--t-verde)', 'var(--t-morado)', 'var(--t-azul)'];
  let h = 0;
  for (let i = 0; i < email.length; i++) h = (h * 31 + email.charCodeAt(i)) >>> 0;
  return palette[h % palette.length];
}

// Palabras de confirmación ("asignar", "autorizar", "eliminar", "traer"...): no distinguen
// mayúsculas/minúsculas ni tildes, y se ignoran los espacios al inicio y al final.
export function coincidePalabra(texto: string, palabra: string): boolean {
  const n = (s: string) => s.normalize('NFD').replace(/[̀-ͯ]/g, '').trim().toLowerCase();
  return n(texto) === n(palabra);
}

// Subtarea comodín "En espera": cambios sin check-in hechos directamente en la rama de una tarea con
// subtareas. No se hace check-in ahí: se crea una rama (subtarea) con nombre, descripción y tipo, y
// los cambios pasan a ella. Es la única con tipo "Sin definir" (ver types.ts).
export function esTareaEnEspera(t: { tipo: string }): boolean {
  return t.tipo === 'Sin definir';
}

/** Rama donde se trabaja una tarea: la suya; una "En espera" usa la de su padre (sus cambios están ahí). */
export function ramaDeTarea(t: Tarea, tareas: Tarea[]): string | null {
  if (t.rama_asociada) return t.rama_asociada;
  if (esTareaEnEspera(t) && t.tarea_padre_id) {
    return tareas.find((p) => p.id === t.tarea_padre_id)?.rama_asociada ?? null;
  }
  return null;
}

export function palabraCambios(n: number): string {
  return n === 1 ? 'envío' : 'envíos';
}
