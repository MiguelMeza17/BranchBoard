import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { api, mensajeDeError, type PlanDescarte } from '../lib/api';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';
import { ConfirmLock } from './ConfirmLock';

export function DescartarPendientesModal({ tarea, ruta, onClose }: { tarea: Tarea; ruta: string | null; onClose: () => void }) {
  const descartar = useStore(s => s.descartarPendientes);
  const contexto = useStore(s => `${s.proyectoActual}|${s.currentEmail}|${s.revisionEquipo}|${s.ramaWorkspace}`);
  const contextoInicial = useRef(contexto);
  const [plan, setPlan] = useState<PlanDescarte | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cargando, setCargando] = useState(true);
  const [enviando, setEnviando] = useState(false);
  const [revision, setRevision] = useState(0);
  const peticion = useRef(0);
  const guardando = useRef(false);
  useEffect(() => {
    if (contexto !== contextoInicial.current) { onClose(); return; }
    const id = ++peticion.current;
    setCargando(true); setPlan(null); setError(null);
    void api.prepararDescartarPendientes(tarea.id, ruta, () => {
      const s = useStore.getState();
      const rama = tarea.rama_asociada ?? s.tareas.find(t => t.id === tarea.tarea_padre_id)?.rama_asociada ?? '';
      const archivos = (s.archivosPendientes[rama] ?? []).filter(a => ruta === null || a.ruta === ruta);
      if (!archivos.length) throw new Error('No hay archivos pendientes en esta selección');
      return { id: `demo-${Date.now()}`, tarea_id: tarea.id, rama, todos: ruta === null, archivos };
    }).then(p => { if (id === peticion.current) setPlan(p); })
      .catch(e => { if (id === peticion.current) setError(mensajeDeError(e)); })
      .finally(() => { if (id === peticion.current) setCargando(false); });
    return () => { peticion.current++; };
  }, [tarea.id, ruta, contexto, revision]);
  const confirmar = async () => {
    if (!plan || guardando.current) return;
    guardando.current = true; setEnviando(true); setError(null);
    try { await descartar(plan); onClose(); }
    catch (e) { setPlan(null); setError(mensajeDeError(e)); }
    finally { guardando.current = false; setEnviando(false); }
  };
  const todos = ruta === null;
  const etiqueta = todos ? 'Descartar todos' : 'Descartar archivo';
  return createPortal(
    <ConfirmLock key={plan?.id ?? `comprobar-${revision}`} open title={todos ? 'Descartar cambios pendientes' : 'Descartar cambios del archivo'}
      onClose={onClose} onConfirm={() => void confirmar()} palabra="descartar" confirmLabel={etiqueta}
      bloqueado={!plan || cargando} ocupado={enviando} error={error}
      description={<div className="space-y-2">
        <p>Se desharán {todos ? 'los cambios locales confirmados de esta rama' : 'los cambios locales del archivo seleccionado'}. Las modificaciones de archivos existentes se perderán.</p>
        {plan && <><p>{plan.archivos.length} {plan.archivos.length === 1 ? 'elemento' : 'elementos'} de este equipo · {plan.rama}</p>
          <ul className="max-h-32 overflow-y-auto break-all font-mono text-xs">{plan.archivos.map(a => <li key={a.ruta}>{a.ruta}</li>)}</ul>
          {plan.archivos.some(a => a.estado.includes('AD')) && <p>Los archivos añadidos dejarán de estar controlados por Unity VC y seguirán en disco.</p>}
        </>}
        <p>Escribe «descartar» y después pulsa «{etiqueta}».</p>
        {cargando && <p role="status">Comprobando rama, archivos y contenido…</p>}
        {enviando && <p role="status">Esperando la revisión de Unity VC y descartando…</p>}
        {!cargando && !plan && <button type="button" className="btn-outline btn-sm" onClick={() => setRevision(r => r + 1)}>Volver a comprobar</button>}
      </div>} />,
    document.body
  );
}
