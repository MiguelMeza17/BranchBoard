import type { Tarea } from '../types';

// Cuándo se terminaría un sprint, un backlog o todo el proyecto. **Mismas reglas en `avance.rs`** (lo que lee la IA).
//
// - Sin nada terminado: ritmo típico, 2 tareas por semana por cada persona con tareas.
// - Con tareas terminadas: manda el ritmo real desde que terminaron la primera, y lo reciente pesa
//   más (a la semana, la mitad). Los días sin terminar nada también cuentan: un proyecto parado se aleja.
// - Con pocas tareas recientes se mezcla con el ritmo de todo el recorrido, para que una sola no la dispare;
//   entre más terminan, menos pesa esa mezcla: si siguen así, la fecha es la de su ritmo actual.
// - Solo mide tareas terminadas, sin importar dónde: estar en producción o en revisión no cuenta.
const POR_PERSONA_AL_DIA = 2 / 7;
const MITAD_DIAS = 7;
const MEZCLA_DIAS = 14;
const TIPICO_DIAS = 14;
export const MAX_ESTIMACION_DIAS = 365;

const diasEntre = (desde: string, hasta: string) =>
  Math.round((Date.parse(`${hasta}T00:00:00Z`) - Date.parse(`${desde}T00:00:00Z`)) / 86_400_000);

/** `inicial`: todavía no hay nada terminado y se usa el ritmo típico. */
export function estimarDias(
  tareas: Pick<Tarea, 'asignado_a' | 'fecha_completada'>[],
  hoy: string
): { dias: number; inicial: boolean } {
  const hecha = (t: { fecha_completada: string | null }) => !!t.fecha_completada && t.fecha_completada <= hoy;
  const faltan = tareas.filter((t) => !hecha(t));
  if (faltan.length === 0) return { dias: 0, inicial: false };
  const personas = Math.max(1, new Set(faltan.map((t) => t.asignado_a?.toLowerCase()).filter(Boolean)).size);
  const tipico = personas * POR_PERSONA_AL_DIA;
  const cierres = tareas.filter(hecha).map((t) => diasEntre(t.fecha_completada!, hoy));
  let ritmo = tipico;
  if (cierres.length > 0) {
    const peso = (dias: number) => 0.5 ** (dias / MITAD_DIAS);
    const recorridos = Math.max(...cierres) + 1;
    let pesoDias = 0;
    for (let i = 0; i < recorridos; i++) pesoDias += peso(i);
    const general = (cierres.length + tipico * TIPICO_DIAS) / (recorridos + TIPICO_DIAS);
    const recientes = cierres.reduce((s, d) => s + peso(d), 0);
    const mezcla = MEZCLA_DIAS / (1 + recientes);
    ritmo = (recientes + general * mezcla) / (pesoDias + mezcla);
  }
  return { dias: Math.min(MAX_ESTIMACION_DIAS, Math.max(1, Math.ceil(faltan.length / ritmo))), inicial: cierres.length === 0 };
}
