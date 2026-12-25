import { useId, useState } from 'react';
import type { ArchivoPendiente } from '../lib/api';
import { Icono } from './Icono';

const estados: Record<string, string> = {
  CH: 'Modificado', AD: 'Añadido', DE: 'Eliminado', LD: 'Eliminado localmente',
  MV: 'Movido', LM: 'Movido localmente', CO: 'En edición', 'CO+CH': 'En edición · modificado',
  CP: 'Copiado', RP: 'Reemplazado', PENDIENTE: 'Pendiente',
};

/** Se muestra en el bloque de la tarea y en su detalle; no crea tareas por archivo. */
export function ArchivosPendientes({ archivos, onDescartar, motivoNoDescartar }: {
  archivos: ArchivoPendiente[];
  onDescartar?: (archivo: ArchivoPendiente) => void;
  motivoNoDescartar?: string;
}) {
  const [abierto, setAbierto] = useState<string | null>(null);
  const id = useId();
  return <ul className="mt-2 max-h-48 space-y-1 overflow-y-auto overscroll-contain pr-1 [scrollbar-width:thin]" aria-label="Archivos con cambios pendientes" tabIndex={0}>
    {archivos.map((archivo, indice) => {
      const partes = archivo.ruta.replace(/\\/g, '/').split('/');
      const nombre = partes.pop();
      const clave = `${archivo.ruta}:${archivo.estado}`;
      const expandido = abierto === clave;
      const detalleId = `${id}-${indice}`;
      const color = archivo.estado.includes('AD') ? 'text-emerald-300' : /DE|LD/.test(archivo.estado) ? 'text-red-300' : 'text-amber-200';
      return <li key={clave} className="rounded-lg border border-border bg-surface-2 text-[12px]">
        <div className="flex items-center">
        <button type="button" className="flex min-w-0 flex-1 items-center gap-2 rounded-lg px-2.5 py-2 text-left transition hover:bg-surface-3"
          aria-expanded={expandido} aria-controls={expandido ? detalleId : undefined}
          onClick={() => setAbierto(expandido ? null : clave)}>
          <Icono nombre="documento" className="h-3.5 w-3.5 shrink-0" />
          <span className="min-w-0 flex-1 truncate font-medium text-text">{nombre}</span>
          <span className={`shrink-0 text-[10px] ${color}`}>{estados[archivo.estado] ?? 'Pendiente'}</span>
        </button>
        {(onDescartar || motivoNoDescartar) && <span className="mr-1 inline-flex shrink-0" title={motivoNoDescartar ?? 'Descartar cambios del archivo'} tabIndex={motivoNoDescartar ? 0 : undefined}>
          <button type="button" aria-label={`Descartar cambios de ${nombre}`} title={motivoNoDescartar ?? 'Descartar cambios del archivo'}
            disabled={!!motivoNoDescartar || !onDescartar} className="btn-ghost h-7 w-7 p-1 text-red-300 disabled:pointer-events-none disabled:opacity-40"
            onClick={e => { e.stopPropagation(); onDescartar?.(archivo); }}><Icono nombre="papelera" className="h-3.5 w-3.5" /></button>
        </span>}
        </div>
        {expandido && <div id={detalleId} className="space-y-1 border-t border-border px-3 py-2 text-[11px]">
          <p className="text-faint">Ubicación</p>
          <p className="break-all font-mono text-muted">{archivo.ruta}</p>
          {archivo.ruta_anterior && <p className="break-all text-muted">Antes: {archivo.ruta_anterior}</p>}
        </div>}
      </li>;
    })}
  </ul>;
}
