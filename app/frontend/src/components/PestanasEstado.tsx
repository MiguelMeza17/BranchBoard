import { pointerWithin, rectIntersection, useDroppable, type CollisionDetection } from '@dnd-kit/core';

/** Ventana delgada (la app al lado de otra, o un celular): los tableros muestran una sola columna. */
export const UNA_COLUMNA = '(max-width: 639px)';

const PREFIJO = 'pestana:';

/** Columna de un destino de arrastre: el id es la columna, o `<grupo>:<columna>`. */
export const columnaDeDestino = (id: string) => id.slice(id.indexOf(':') + 1);

/** Sobre una pestaña manda el puntero: la tarjeta es tan ancha que las toca todas. */
export const alSoltarEnPestana: CollisionDetection = (args) => {
  const pestana = pointerWithin(args).filter((c) => String(c.id).startsWith(PREFIJO));
  return pestana.length > 0 ? pestana : rectIntersection(args);
};

interface Columna<C extends string> {
  id: C;
  label: string;
  dot: string;
}

function Pestana<C extends string>({ col, activa, cuantas, onElegir }: { col: Columna<C>; activa: boolean; cuantas: number; onElegir: () => void }) {
  const { setNodeRef, isOver } = useDroppable({ id: PREFIJO + col.id });
  return (
    <button
      ref={setNodeRef}
      type="button"
      aria-pressed={activa}
      onClick={onElegir}
      className={`flex min-w-0 flex-col items-center gap-0.5 rounded-lg border px-0.5 py-1.5 text-[10px] font-medium leading-tight transition ${
        isOver
          ? 'border-primary bg-primary-soft text-text ring-2 ring-primary/40'
          : activa
            ? 'border-border-strong bg-surface-3 text-text'
            : 'border-transparent text-muted hover:text-text'
      }`}
    >
      <span className="flex items-center gap-1 text-xs font-semibold">
        <span className="h-2 w-2 rounded-full" style={{ background: col.dot }} />
        {cuantas}
      </span>
      {col.label}
    </button>
  );
}

/** Los estados como pestañas, siempre a la vista: se toca una para verla o se le suelta una tarea para moverla. */
export function PestanasEstado<C extends string>({
  columnas,
  elegida,
  cuantas,
  onElegir,
}: {
  columnas: Columna<C>[];
  elegida: C;
  cuantas: (id: C) => number;
  onElegir: (id: C) => void;
}) {
  return (
    <div className="sticky top-0 z-10 mb-3 grid grid-cols-5 gap-0.5 rounded-xl border border-border bg-surface p-1 shadow-card">
      {columnas.map((col) => (
        <Pestana key={col.id} col={col} activa={col.id === elegida} cuantas={cuantas(col.id)} onElegir={() => onElegir(col.id)} />
      ))}
    </div>
  );
}
