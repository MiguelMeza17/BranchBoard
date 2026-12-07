import type { ArchivoPendiente } from '../lib/api';
import { Icono } from './Icono';

const estados: Record<string, string> = {
  CH: 'Modificado', AD: 'Añadido', DE: 'Eliminado', LD: 'Eliminado localmente',
  MV: 'Movido', LM: 'Movido localmente', CO: 'Checkout', 'CO+CH': 'Checkout · modificado',
  CP: 'Copiado', RP: 'Reemplazado', PENDIENTE: 'Pendiente',
};

/** Se muestra en el bloque de la tarea y en su detalle; no crea tareas por archivo. */
export function ArchivosPendientes({ archivos }: { archivos: ArchivoPendiente[] }) {
  return <ul className="mt-2 space-y-1" aria-label="Archivos con cambios pendientes">
    {archivos.map((archivo) => {
      const partes = archivo.ruta.replace(/\\/g, '/').split('/');
      const nombre = partes.pop();
      const carpeta = partes.join('/');
      const color = archivo.estado.includes('AD') ? 'text-emerald-300' : /DE|LD/.test(archivo.estado) ? 'text-red-300' : 'text-amber-200';
      return <li key={`${archivo.ruta}:${archivo.estado}`} className="flex items-start gap-2 rounded-lg border border-border bg-surface-2 px-3 py-2 text-[12px]">
        <Icono nombre="documento" className="mt-0.5 h-4 w-4 shrink-0" />
        <div className="min-w-0 flex-1">
          <div className="break-all font-medium text-text">{nombre}</div>
          {carpeta && <div className="break-all font-mono text-[10px] text-faint">{carpeta}/</div>}
          {archivo.ruta_anterior && <div className="break-all text-[10px] text-muted">Antes: {archivo.ruta_anterior}</div>}
        </div>
        <span className={`shrink-0 text-[10px] ${color}`}>{estados[archivo.estado] ?? 'Pendiente'}</span>
      </li>;
    })}
  </ul>;
}
