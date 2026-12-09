import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useStore } from '../store/useStore';
import { api, mensajeDeError, type PlanEliminarCheckin } from '../lib/api';
import { motivoNoEliminarCheckin } from '../lib/permisos';
import type { Commit, Tarea } from '../types';
import { ConfirmLock } from './ConfirmLock';
import { Icono } from './Icono';

export function EliminarCheckinBoton({ commit, tarea }: { commit: Commit; tarea: Tarea }) {
  const usuario = useStore(s => s.currentUser());
  const commits = useStore(s => s.commits);
  const eliminar = useStore(s => s.eliminarCheckin);
  const operando = useStore(s => s.eliminandoCheckin || s.checkinEnCurso);
  const contexto = useStore(s => `${s.proyectoActual}|${s.currentEmail}|${s.revisionEquipo}`);
  const motivo = motivoNoEliminarCheckin(usuario, commit, commits, tarea);
  const [abierto, setAbierto] = useState(false);
  const [plan, setPlan] = useState<PlanEliminarCheckin | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cargando, setCargando] = useState(false);
  const [enviando, setEnviando] = useState(false);
  const peticion = useRef(0);
  const guardando = useRef(false);
  useEffect(() => {
    setAbierto(false);
    setCargando(false);
    setPlan(null);
    return () => { peticion.current++; };
  }, [contexto]);
  const cerrar = () => { if (!guardando.current) { peticion.current++; setAbierto(false); setCargando(false); } };
  const abrir = async () => {
    if (motivo || operando || cargando) return;
    const id = ++peticion.current;
    setAbierto(true); setPlan(null); setError(null); setCargando(true);
    try {
      const preparado = await api.prepararEliminarCheckin(tarea.id, commit.hash, () => ({
        tarea_id: tarea.id, changeset: Number(commit.hash), titulo: commit.mensaje, autor: commit.autor, rama: tarea.rama_asociada ?? '',
      }));
      if (id === peticion.current) setPlan(preparado);
    } catch (e) { if (id === peticion.current) setError(mensajeDeError(e)); }
    finally { if (id === peticion.current) setCargando(false); }
  };
  const confirmar = async () => {
    if (!plan || motivo || guardando.current) return;
    guardando.current = true; setEnviando(true); setError(null);
    try { await eliminar(tarea.id, commit.hash); setAbierto(false); }
    catch (e) { setError(mensajeDeError(e)); }
    finally { guardando.current = false; setEnviando(false); }
  };
  const titulo = `Eliminar check-in ${commit.hash}`;
  return (
    <span className="inline-flex shrink-0" tabIndex={motivo ? 0 : undefined} title={motivo ?? titulo}
      onClick={e => e.stopPropagation()}>
      <button type="button" aria-label={titulo} title={motivo ?? titulo}
        className="btn-ghost h-7 w-7 rounded-md p-1 text-red-300 disabled:pointer-events-none disabled:opacity-40"
        disabled={!!motivo || operando || cargando} onClick={() => void abrir()}>
        <Icono nombre="papelera" className="h-3.5 w-3.5" />
      </button>
      {abierto && createPortal(
        <ConfirmLock open onClose={cerrar} onConfirm={() => void confirmar()} title={titulo}
          palabra="eliminar" confirmLabel="Eliminar" tone="danger" ocupado={enviando} error={error}
          bloqueado={!plan || cargando || !!motivo || (operando && !enviando)}
          description={<><b>{plan?.titulo ?? commit.mensaje}</b><p className="mt-2">Se eliminará el check-in {commit.hash} de la rama {plan?.rama ?? tarea.rama_asociada}. Se perderán los cambios guardados en él. Esta acción no se puede deshacer.</p><p className="mt-2">Escribe «eliminar» y después pulsa «Eliminar».</p>{cargando && <p role="status" className="mt-2">Comprobando el check-in en Unity…</p>}{enviando && <p role="status" className="mt-2">Esperando la revisión de Unity VC y eliminando…</p>}</>} />,
        document.body)}
    </span>
  );
}
