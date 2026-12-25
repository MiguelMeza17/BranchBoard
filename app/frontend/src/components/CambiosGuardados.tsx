import { useState } from 'react';
import { createPortal } from 'react-dom';
import { mensajeDeError, type CambiosGuardados } from '../lib/api';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';
import { ConfirmLock } from './ConfirmLock';
import { Modal } from './Modal';

const cuantos = (n: number) => `${n} ${n === 1 ? 'archivo guardado' : 'archivos guardados'}`;

function Lista({ guardado }: { guardado: CambiosGuardados }) {
  return (
    <div className="min-w-0 rounded-lg border border-border bg-surface-2 px-3 py-2">
      <p className="text-[12px] text-text">{cuantos(guardado.archivos.length)} · {new Date(guardado.fecha).toLocaleString()}</p>
      <ul className="mt-1 max-h-32 overflow-y-auto break-all font-mono text-[11px] text-muted">
        {guardado.archivos.map((a) => <li key={a}>{a}</li>)}
      </ul>
    </div>
  );
}

/** En los detalles de una tarea: sus cambios guardados para después, con recuperar y descartar. */
export function CambiosGuardadosSeccion({ tarea }: { tarea: Tarea }) {
  const todos = useStore((s) => s.guardados);
  const recuperar = useStore((s) => s.recuperarGuardados);
  const descartar = useStore((s) => s.descartarGuardados);
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [borrar, setBorrar] = useState<CambiosGuardados | null>(null);
  const suyos = todos.filter((g) => g.tarea_id === tarea.id);
  if (suyos.length === 0) return null;
  const hacer = async (f: () => Promise<unknown>) => {
    if (ocupado) return;
    setOcupado(true); setError(null);
    try { await f(); setBorrar(null); }
    catch (e) { setError(mensajeDeError(e)); }
    finally { setOcupado(false); }
  };
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <dt className="mb-2 text-xs font-semibold text-muted">Guardados para después ({suyos.length})</dt>
      <div className="space-y-2">
        {suyos.map((g) => (
          <div key={g.shelve}>
            <Lista guardado={g} />
            <div className="mt-1.5 flex justify-end gap-2">
              <button type="button" className="btn-ghost btn-sm text-red-300" disabled={ocupado} onClick={() => { setError(null); setBorrar(g); }}>Descartar</button>
              <button type="button" className="btn-outline btn-sm" disabled={ocupado} onClick={() => void hacer(() => recuperar(g))}>{ocupado ? 'Un momento…' : 'Recuperar'}</button>
            </div>
          </div>
        ))}
      </div>
      {error && !borrar && <p role="alert" className="mt-2 break-words text-[12px] text-red-300">{error}</p>}
      {borrar && createPortal(
        <ConfirmLock open title="Descartar cambios guardados" palabra="descartar" confirmLabel="Descartar" ocupado={ocupado} error={error}
          description={`Se borran ${cuantos(borrar.archivos.length)} de ${tarea.id}. No se podrán recuperar.`}
          onClose={() => { if (!ocupado) setBorrar(null); }} onConfirm={() => void hacer(() => descartar(borrar))} />,
        document.body,
      )}
    </div>
  );
}

/** Al abrir en Unity una tarea que tiene cambios guardados: recuperarlos antes o abrir sin ellos. */
export function RecuperarGuardadosModal() {
  const pedido = useStore((s) => s.ofrecerGuardados);
  const todos = useStore((s) => s.guardados);
  const tarea = useStore((s) => s.tareas.find((t) => t.id === pedido?.tareaId));
  const cerrar = useStore((s) => s.cerrarOfrecerGuardados);
  const recuperar = useStore((s) => s.recuperarGuardados);
  const abrir = useStore((s) => s.abrirEnUnity);
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Si hay varios, el más reciente; los demás quedan en los detalles de la tarea.
  const guardado = todos.filter((g) => g.tarea_id === pedido?.tareaId).sort((a, b) => b.shelve - a.shelve)[0];
  if (!pedido?.rama || !tarea || !guardado) return null;
  const rama = pedido.rama;
  const salir = () => { setError(null); cerrar(); };
  const conCambios = async () => {
    setOcupado(true); setError(null);
    try {
      const listos = await recuperar(guardado);
      salir();
      if (listos) abrir(tarea.id, rama, undefined, true);
    } catch (e) { setError(mensajeDeError(e)); }
    finally { setOcupado(false); }
  };
  return (
    <Modal open onClose={() => { if (!ocupado) salir(); }} title={`Tienes cambios guardados en ${tarea.titulo}`} subtitle={tarea.id}
      footer={<>
        <button type="button" className="btn-ghost btn-sm" disabled={ocupado} onClick={() => { salir(); abrir(tarea.id, rama, undefined, true); }}>Abrir sin recuperarlos</button>
        <button type="button" className="btn-primary btn-sm" disabled={ocupado} onClick={() => void conCambios()}>{ocupado ? 'Recuperando…' : 'Recuperar y abrir'}</button>
      </>}>
      <div className="space-y-3 text-sm">
        <p className="text-muted">Los guardaste para después. Si los recuperas, vuelven a tu carpeta sin enviar, como los dejaste.</p>
        <Lista guardado={guardado} />
        {error && <p role="alert" className="break-words text-red-300">{error}</p>}
      </div>
    </Modal>
  );
}
