import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { enTauri, mensajeDeError } from '../lib/api';
import { useStore } from '../store/useStore';
import { TIPOS_TAREA, type Tarea, type TipoTarea } from '../types';
import { ArchivosPendientes } from './ArchivosPendientes';
import { Modal } from './Modal';

export function HacerCheckinModal({ tarea, rama, onClose }: { tarea: Tarea; rama: string; onClose: () => void }) {
  const hacerCheckin = useStore((s) => s.hacerCheckin);
  const refrescar = useStore((s) => s.refrescarRamaWorkspace);
  const ocupado = useStore((s) => s.checkinEnCurso);
  const ramaActual = useStore((s) => s.ramaWorkspace);
  const archivosPorRama = useStore((s) => s.archivosPendientes);
  const archivos = archivosPorRama[rama] ?? [];
  const n = useStore((s) => s.cambiosSinCheckin[rama] ?? 0);
  const errorConsulta = useStore((s) => s.errorCambiosSinCheckin);
  const [titulo, setTitulo] = useState('');
  const [descripcion, setDescripcion] = useState('');
  const [tipo, setTipo] = useState<TipoTarea>(TIPOS_TAREA.includes(tarea.tipo) ? tarea.tipo : TIPOS_TAREA[0]);
  const [error, setError] = useState<string | null>(null);
  const [consultando, setConsultando] = useState(enTauri() && n === 0);
  const enRama = !enTauri() || ramaActual?.replace(/\/+$/, '').toLowerCase() === rama.replace(/\/+$/, '').toLowerCase();

  useEffect(() => {
    let vigente = true;
    void refrescar().finally(() => { if (vigente) setConsultando(false); });
    return () => { vigente = false; };
  }, [refrescar]);

  // Escape cierra solo este formulario, sin cerrar los detalles de la tarea.
  useEffect(() => {
    const escapar = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (!ocupado) onClose();
    };
    window.addEventListener('keydown', escapar, true);
    return () => window.removeEventListener('keydown', escapar, true);
  }, [ocupado, onClose]);

  const confirmar = async () => {
    if (ocupado || consultando || !enRama || n === 0 || !titulo.trim() || errorConsulta) return;
    setError(null);
    try {
      await hacerCheckin(rama, { titulo, descripcion, tipo });
      onClose();
    } catch (e) {
      setError(mensajeDeError(e));
    }
  };

  return createPortal(<Modal open title="Enviar cambios" subtitle={tarea.titulo} size="md"
    onClose={() => { if (!ocupado) onClose(); }}
    footer={<>
      <button type="button" className="btn-ghost btn-sm" disabled={ocupado} onClick={onClose}>Cancelar</button>
      <button type="button" className="btn-primary btn-sm"
        disabled={ocupado || consultando || !enRama || n === 0 || !titulo.trim() || !!errorConsulta}
        onClick={() => void confirmar()}>{ocupado ? 'Guardando…' : 'Enviar cambios'}</button>
    </>}>
    <div className="space-y-3 text-sm">
      <p className="break-all font-mono text-[11px] text-muted">{rama}</p>
      <p className="text-muted">{consultando ? 'Consultando cambios…' : `${n} ${n === 1 ? 'archivo pendiente' : 'archivos pendientes'}`}</p>
      {!consultando && !enRama && <p role="alert" className="text-warn">Esta rama no está abierta en tu carpeta del proyecto. Ábrela en Unity antes de enviar cambios.</p>}
      {errorConsulta && <p role="alert" className="text-warn">{errorConsulta}</p>}
      <ArchivosPendientes archivos={archivos} />
      <label className="block"><span className="mb-1 block text-xs text-faint">Título</span>
        <input className="input" autoFocus value={titulo} disabled={ocupado} onChange={(e) => setTitulo(e.target.value)} placeholder="Qué cambiaste, en una línea" /></label>
      <label className="block"><span className="mb-1 block text-xs text-faint">Descripción</span>
        <textarea className="input min-h-[72px] resize-y" value={descripcion} disabled={ocupado} onChange={(e) => setDescripcion(e.target.value)} placeholder="Detalles del cambio (opcional)" /></label>
      <label className="block"><span className="mb-1 block text-xs text-faint">Tipo</span>
        <select className="input" value={tipo} disabled={ocupado} onChange={(e) => setTipo(e.target.value as TipoTarea)}>
          {TIPOS_TAREA.map((t) => <option key={t} value={t}>{t}</option>)}
        </select></label>
      {error && <p role="alert" className="text-red-300">{error}</p>}
    </div>
  </Modal>, document.body);
}
