import { useState, type ReactNode } from 'react';
import { mensajeDeError } from '../lib/api';
import { motivoNoDescartarPendientes } from '../lib/permisos';
import { esTareaEnEspera } from '../lib/ui';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';
import { ArchivosPendientes } from './ArchivosPendientes';
import { DescartarPendientesModal } from './DescartarPendientesModal';
import { HacerCheckinModal } from './HacerCheckinModal';
import { Modal } from './Modal';

function Opcion({ titulo, motivo, ocupado, onClick, peligro, children }: {
  titulo: string; motivo?: string; ocupado: boolean; onClick: () => void; peligro?: boolean; children: ReactNode;
}) {
  return (
    <button type="button" disabled={!!motivo || ocupado} onClick={onClick}
      className="block w-full rounded-lg border border-border bg-surface-2 px-3 py-2.5 text-left transition enabled:hover:bg-surface-3 disabled:opacity-50">
      <span className={`block font-semibold ${peligro ? 'text-red-300' : 'text-text'}`}>{titulo}</span>
      <span className="mt-0.5 block text-[12px] text-muted">{motivo ?? children}</span>
    </button>
  );
}

/** Al cambiar de rama con cambios sin enviar: muestra de qué tarea son y deja enviarlos, llevarlos a la
 * tarea de destino, guardarlos para después o descartarlos. Cuando la carpeta queda limpia, el cambio de rama sigue solo. */
export function CambiosSinEnviarModal() {
  const pedido = useStore((s) => s.cambioDeRama);
  const tareas = useStore((s) => s.tareas);
  const ramaWorkspace = useStore((s) => s.ramaWorkspace);
  const archivosPorRama = useStore((s) => s.archivosPendientes);
  const usuario = useStore((s) => s.currentUser());
  const cerrar = useStore((s) => s.cerrarCambioDeRama);
  const seguir = useStore((s) => s.seguirCambioDeRama);
  const refrescar = useStore((s) => s.refrescarRamaWorkspace);
  const guardar = useStore((s) => s.guardarCambios);
  const [abierto, setAbierto] = useState<'enviar' | 'descartar' | null>(null);
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const destino = tareas.find((t) => t.id === pedido?.tareaId);
  if (!pedido || !destino) return null;

  const rama = (ramaWorkspace ?? '').split(' @ ')[0];
  const archivos = Object.entries(archivosPorRama).find(([r]) => r.toLowerCase() === rama.toLowerCase())?.[1] ?? [];
  const origen = tareas.find((t) => !t.eliminada && t.rama_asociada?.toLowerCase() === rama.toLowerCase());
  const conSubtareas = (t: Tarea) => tareas.some((h) => h.tarea_padre_id === t.id && !h.eliminada);
  const sinTarea = 'Tu carpeta no está en la rama de una tarea.';
  const noEnviar = !origen ? sinTarea
    : conSubtareas(origen) ? `${origen.id} tiene subtareas: aquí no se envían cambios. Puedes crear una subtarea con ellos desde sus detalles.`
    : undefined;
  const noDescartar = !origen ? sinTarea : motivoNoDescartarPendientes(usuario, origen, tareas, rama);
  const noLlevar = pedido.hash ? 'Vas a abrir un envío anterior: ahí no se pueden llevar cambios.'
    : conSubtareas(destino) || esTareaEnEspera(destino) ? `${destino.id} tiene subtareas: allí no se envían cambios.`
    : undefined;

  const salir = () => { setAbierto(null); setError(null); cerrar(); };
  const continuar = async (llevar: boolean, antes?: () => Promise<void>) => {
    if (ocupado) return;
    setOcupado(true); setError(null);
    try { await antes?.(); await seguir(llevar); }
    catch (e) { setError(mensajeDeError(e)); void refrescar(); }
    finally { setOcupado(false); }
  };
  // Al cerrar el envío o el descarte: si ya no queda nada sin enviar, el cambio de rama sigue.
  const alVolver = async () => {
    setAbierto(null);
    await refrescar();
    const s = useStore.getState();
    if (s.cambioDeRama && !s.errorCambiosSinCheckin && s.cambiosSinCheckin[rama] === 0) await continuar(false);
  };

  return (
    <>
      <Modal open={!abierto} size="lg" onClose={() => { if (!ocupado) salir(); }}
        title={`Cambios sin enviar en ${origen ? origen.titulo : rama || 'tu carpeta'}`}
        subtitle={origen ? `${origen.id} · ${rama}` : undefined}
        footer={<button type="button" className="btn-ghost btn-sm" disabled={ocupado} onClick={salir}>Quedarme aquí</button>}>
        <div className="space-y-3 text-sm">
          <p className="text-muted">
            Antes de cambiar a <b className="text-text">{destino.id} {destino.titulo}</b>, elige qué hacer con{' '}
            {archivos.length === 1 ? 'este archivo' : `estos ${archivos.length || ''} archivos`}. Si Unity está abierto, guarda primero la escena.
          </p>
          <ArchivosPendientes archivos={archivos} />
          <div className="grid gap-2 sm:grid-cols-2">
            <Opcion titulo="Guardarlos para después" motivo={noDescartar} ocupado={ocupado} onClick={() => void continuar(false, () => guardar(origen!.id))}>
              Quedan apartados en {origen?.id}, sin enviarlos. Al volver los recuperas.
            </Opcion>
            <Opcion titulo="Enviar los cambios" motivo={noEnviar} ocupado={ocupado} onClick={() => setAbierto('enviar')}>
              Quedan en la rama de {origen?.id}, a la vista del equipo.
            </Opcion>
            <Opcion titulo={`Llevarlos a ${destino.id}`} motivo={noLlevar} ocupado={ocupado} onClick={() => void continuar(true)}>
              Salen de {origen?.id ?? 'esta rama'} y siguen sin enviar en {destino.titulo}.
            </Opcion>
            <Opcion titulo="Descartarlos" motivo={noDescartar} ocupado={ocupado} peligro onClick={() => setAbierto('descartar')}>
              Se pierden. Te pedirá confirmar.
            </Opcion>
          </div>
          {ocupado && <p role="status" className="text-muted">Cambiando de rama…</p>}
          {error && <p role="alert" className="break-words text-red-300">{error}</p>}
        </div>
      </Modal>
      {abierto === 'enviar' && origen && <HacerCheckinModal tarea={origen} rama={rama} onClose={() => void alVolver()} />}
      {abierto === 'descartar' && origen && <DescartarPendientesModal tarea={origen} ruta={null} onClose={() => void alVolver()} />}
    </>
  );
}
