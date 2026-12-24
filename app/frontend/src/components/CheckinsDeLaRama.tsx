import { useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useStore } from '../store/useStore';
import { useEntrantes } from '../lib/useEntrantes';
import { enTauri } from '../lib/api';
import { esTareaEnEspera } from '../lib/ui';
import { ramaDeTarea } from './AccionesRama';
import { DetalleCommit } from './HistorialRamas';
import { Modal } from './Modal';
import { Avatar } from './primitives';
import { TIPOS_TAREA } from '../types';
import type { Commit, Tarea, TipoTarea } from '../types';
import { Icono, IconoEnLinea } from './Icono';
import { ArchivosPendientes } from './ArchivosPendientes';
import { HacerCheckinModal } from './HacerCheckinModal';
import { EliminarCheckinBoton } from './EliminarCheckinBoton';
import { DescartarPendientesModal } from './DescartarPendientesModal';
import { motivoNoDescartarPendientes } from '../lib/permisos';
import { ConfirmarSubtarea } from './CrearSubtarea';

const fecha = (iso: string) => new Date(iso).toLocaleString();

// Las ventanas de detalle se abren encima de la de la tarea, que tiene transform (animación): sin
// portal quedarían recortadas dentro de ella.
const portal = (n: ReactNode) => createPortal(n, document.body);

// Check-ins de la rama, en los detalles de la tarea: los guardados hechos en su propia rama.
// Click en un check-in: su detalle, con "Abrir en Unity" en ese changeset.
export function CheckinsDeLaRama({ tarea }: { tarea: Tarea }) {
  const tareas = useStore((s) => s.tareas);
  const commits = useStore((s) => s.commits);
  const usuarios = useStore((s) => s.usuarios);
  const showToast = useStore((s) => s.showToast);
  const abrirEnUnity = useStore((s) => s.abrirEnUnity);
  const [ver, setVer] = useState<number | null>(null);
  const rama = ramaDeTarea(tarea, tareas);
  if (esTareaEnEspera(tarea) || !rama) return null;
  const lista: Commit[] = commits
    .filter((c) => c.tarea_id === tarea.id)
    .sort((a, b) => /^[1-9]\d*$/.test(a.hash) && /^[1-9]\d*$/.test(b.hash)
      ? (BigInt(a.hash) < BigInt(b.hash) ? 1 : BigInt(a.hash) > BigInt(b.hash) ? -1 : 0)
      : b.fecha.localeCompare(a.fecha));
  const viendo = ver !== null ? lista[ver] : undefined;
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <dt className="mb-2 text-xs font-semibold text-muted"><IconoEnLinea nombre="checkin" />Check-ins de la rama ({lista.length})</dt>
      {lista.length === 0 && <p className="text-[12px] text-faint">Todavía no hay check-ins en esta rama.</p>}
      <ul className="max-h-56 space-y-1 overflow-y-auto">
        {lista.map((c, i) => (
          <li
            key={c.id}
            onClick={() => setVer(i)}
            className="flex cursor-pointer items-center gap-2 rounded-lg border border-border bg-surface-2 px-3 py-1.5 transition hover:bg-surface-3"
          >
            <span className="font-mono text-[11px] text-faint">{c.hash}</span>
            <span className="min-w-0 flex-1 truncate text-[12px] text-text">{c.mensaje}</span>
            <span className="text-[11px] text-faint">{fecha(c.fecha)}</span>
            <Avatar email={c.autor} size={18} />
            <EliminarCheckinBoton commit={c} tarea={tarea} />
          </li>
        ))}
      </ul>
      {viendo &&
        ver !== null &&
        portal(
          <DetalleCommit
            commit={viendo}
            posicion={lista.length - ver}
            total={lista.length}
            usuario={usuarios.find((u) => u.email === viendo.autor)}
            onCerrar={() => setVer(null)}
            onCopiar={(hash) => {
              navigator.clipboard?.writeText(hash);
              showToast(`Hash ${hash} copiado`, 'info');
            }}
            onAnterior={ver < lista.length - 1 ? () => setVer(ver + 1) : undefined}
            onSiguiente={ver > 0 ? () => setVer(ver - 1) : undefined}
            onAbrirUnity={() => {
              abrirEnUnity(viendo.tarea_id, rama, viendo.hash);
              setVer(null);
            }}
          />
        )}
    </div>
  );
}

// Cambios entrantes (incoming changes, #110): lo que ya llegó a la rama de esta tarea (merges de sus
// subtareas terminadas) y el workspace de esta máquina todavía no tiene. Unirlos es opcional y se
// unen TODOS JUNTOS: en Unity VC es `cm update .` y no se puede unir una subtarea sola (traer solo
// una deja la rama con dos cabezas). Por eso no hay "Unir" por subtarea: el detalle es informativo.
export function CambiosEntrantes({ tarea }: { tarea: Tarea }) {
  const tareas = useStore((s) => s.tareas);
  const commits = useStore((s) => s.commits);
  const abrirEnUnity = useStore((s) => s.abrirEnUnity);
  const [ver, setVer] = useState<string | null>(null);
  // Una tarea terminada ya se mergeó y su rama está cerrada: no tiene workspace al que le falte nada.
  // Sale en toda rama con subtareas (aunque esté en 0): ahí es donde llegan sus merges. Las ramas sin
  // subtareas no la muestran.
  const conHijas = tareas.some((t) => t.tarea_padre_id === tarea.id && !t.eliminada);
  const visible = !!tarea.rama_asociada && tarea.estado !== 'terminada' && conHijas;
  const entrantes = useEntrantes(tarea, visible);
  if (!visible || !tarea.rama_asociada) return null;
  const rama = tarea.rama_asociada;
  const { subtareas, otros, enRama, ramaActual, hayAlgo, uniendo } = entrantes;
  const total = subtareas.length + otros;
  const viendo = subtareas.find((h) => h.id === ver);
  const suyos = viendo ? commits.filter((c) => c.tarea_id === viendo.id).sort((a, b) => b.fecha.localeCompare(a.fecha)) : [];
  const tambien = viendo
    ? [...subtareas.filter((h) => h.id !== viendo.id).map((h) => h.id), ...(otros > 0 ? [`${otros} changeset${otros === 1 ? '' : 's'} más`] : [])]
    : [];
  const botonUnir = (alTerminar?: () => void) => (
    <button
      type="button"
      className="btn-primary btn-sm"
      disabled={uniendo}
      onClick={async () => {
        if (await entrantes.unir()) alTerminar?.();
      }}
    >
      {uniendo ? 'Uniendo…' : `⇣ Unir todo (${total})`}
    </button>
  );
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <dt className="mb-2 text-xs font-semibold text-muted">⇣ Incoming changes ({enRama ? total : '—'})</dt>
      {!enRama ? (
        <div className="flex flex-wrap items-center gap-2 text-[12px] text-faint">
          <span className="min-w-0 flex-1">
            Tu workspace está en <span className="font-mono">{ramaActual ?? 'otra rama'}</span>: cámbiate a esta rama para ver y unir lo
            que le llegó.
          </span>
          <button type="button" className="btn-outline btn-sm" onClick={() => abrirEnUnity(tarea.id, rama)}>
            <Icono nombre="unity" className="h-4 w-4" /> Abrir en Unity
          </button>
        </div>
      ) : !hayAlgo ? (
        <p className="text-[12px] text-faint">Tu workspace ya tiene todo lo que llegó a esta rama.</p>
      ) : (
        <>
          <p className="mb-1.5 text-[11px] text-sky-300">
            Llegaron cambios a esta rama que tu workspace aún no tiene. Unirlos es opcional y se unen <b>todos juntos</b>: Unity VC no
            permite unir una subtarea sola.
          </p>
          <ul className="space-y-1">
            {subtareas.map((h) => {
              const n = commits.filter((c) => c.tarea_id === h.id).length;
              return (
                <li
                  key={h.id}
                  onClick={() => setVer(h.id)}
                  className="cursor-pointer rounded-lg border border-sky-500/30 bg-sky-500/10 px-3 py-1.5 transition hover:bg-sky-500/20"
                >
                  <div className="flex items-center gap-2">
                    <span className="font-mono text-[11px] text-faint">{h.id}</span>
                    <span className="min-w-0 flex-1 truncate text-[12px] text-text">{h.titulo}</span>
                    {h.asignado_a && <Avatar email={h.asignado_a} size={18} />}
                  </div>
                  <p className="mt-0.5 text-[11px] text-muted">
                    Terminada{h.fecha_completada && <> el {h.fecha_completada}</>} · {n} {n === 1 ? 'check-in' : 'check-ins'} · desde{' '}
                    <span className="font-mono">{h.rama_asociada}</span>
                  </p>
                </li>
              );
            })}
            {otros > 0 && (
              <li className="rounded-lg border border-sky-500/20 px-3 py-1.5 text-[11px] text-muted">
                {otros === 1
                  ? '+ 1 changeset que no viene de una subtarea de BranchBoard (ej. un merge hecho directamente en Unity VC). También llega al unir.'
                  : `+ ${otros} changesets que no vienen de una subtarea de BranchBoard (ej. merges hechos directamente en Unity VC). También llegan al unir.`}
              </li>
            )}
          </ul>
          <div className="mt-2 flex justify-end">{botonUnir()}</div>
        </>
      )}
      {viendo &&
        portal(
          <Modal
            open
            onClose={() => setVer(null)}
            title={`⇣ ${viendo.titulo}`}
            subtitle={`Incoming change de ${viendo.id} hacia ${rama}`}
            size="md"
            footer={
              <div className="flex w-full items-center justify-end gap-2">
                <button
                  type="button"
                  className="btn-outline btn-sm"
                  onClick={() => {
                    abrirEnUnity(tarea.id, rama);
                    setVer(null);
                  }}
                >
                  <Icono nombre="unity" className="h-4 w-4" /> Abrir en Unity
                </button>
                {botonUnir(() => setVer(null))}
              </div>
            }
          >
            <div className="space-y-3 text-sm">
              <p className="rounded-lg border border-sky-500/30 bg-sky-500/10 px-3 py-2 text-[12px] text-sky-200">
                {viendo.id} ya se terminó y sus cambios se mergearon a <span className="font-mono">{rama}</span>, pero tu workspace todavía no
                tiene esos cambios. Ya son de esta rama: no es un préstamo y no hay que devolverlos. Unirlos es opcional.
              </p>
              {tambien.length > 0 && (
                <p className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">
                  <IconoEnLinea nombre="alerta" sinColor />
                  No se puede unir solo {viendo.id}: Unity VC actualiza el workspace hasta el último cambio de la rama. Al unir también
                  llega: {tambien.join(', ')}.
                </p>
              )}
              <dl className="grid grid-cols-2 gap-3">
                <div>
                  <dt className="text-xs text-faint">Desde la rama</dt>
                  <dd className="font-mono text-text">{viendo.rama_asociada}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Terminada</dt>
                  <dd className="text-text">{viendo.fecha_completada ?? '—'}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Trabajada por</dt>
                  <dd className="text-text">{viendo.asignado_a ?? '—'}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Tipo</dt>
                  <dd className="text-text">{viendo.tipo}</dd>
                </div>
              </dl>
              <div>
                <dt className="mb-1 text-xs text-faint">Check-ins que trae ({suyos.length})</dt>
                {suyos.length === 0 ? (
                  <p className="text-[12px] text-faint">Sin check-ins registrados.</p>
                ) : (
                  <ul className="max-h-48 space-y-1 overflow-y-auto">
                    {suyos.map((c) => (
                      <li key={c.id} className="flex items-center gap-2 rounded-lg border border-border bg-surface-2 px-3 py-1.5">
                        <span className="font-mono text-[11px] text-faint">{c.hash}</span>
                        <span className="min-w-0 flex-1 truncate text-[12px] text-text">{c.mensaje}</span>
                        <span className="text-[11px] text-faint">{fecha(c.fecha)}</span>
                        <Avatar email={c.autor} size={18} />
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          </Modal>
        )}
    </div>
  );
}

// Pending changes: cambios sin check-in en el workspace de la rama de la tarea (cm status).
// - Rama sin subtareas: "Hacer check-in" (título, descripción, tipo); queda en sus check-ins.
// - Rama con subtareas: ahí no se hace check-in. Los cambios salen como "En espera" y se guardan
//   creando una rama (nombre, detalles, tipo): la "En espera" pasa a ser esa subtarea.
// Click: su detalle, con "Abrir en Unity" y la acción que corresponda.
export function PendingChanges({ tarea }: { tarea: Tarea }) {
  const tareas = useStore((s) => s.tareas);
  const sinCheckin = useStore((s) => s.cambiosSinCheckin);
  const archivosLocales = useStore((s) => s.archivosPendientes);
  const actividad = useStore((s) => s.actividadPendiente);
  const correoLocal = useStore((s) => s.currentEmail);
  const errorPendientes = useStore((s) => s.errorCambiosSinCheckin);
  const refrescarPendientes = useStore((s) => s.refrescarRamaWorkspace);
  const abrirEnUnity = useStore((s) => s.abrirEnUnity);
  const crearRamaDesdeEspera = useStore((s) => s.crearRamaDesdeEspera);
  const usuario = useStore(s => s.currentUser());
  const ramaWorkspace = useStore(s => s.ramaWorkspace);
  const operando = useStore(s => s.descartandoPendientes || s.eliminandoCheckin || s.checkinEnCurso);
  const [descarte, setDescarte] = useState<{ ruta: string | null } | null>(null);
  const [abierto, setAbierto] = useState(false);
  const [confirmarNivel, setConfirmarNivel] = useState(false);
  const [mensaje, setMensaje] = useState('');
  const [descripcion, setDescripcion] = useState('');
  const [tipo, setTipo] = useState<TipoTarea>(TIPOS_TAREA[0]);
  const rama = ramaDeTarea(tarea, tareas);
  if (!rama || tarea.estado === 'terminada') return null;
  const n = sinCheckin[rama] ?? (enTauri() ? undefined : 0);
  const reportes = actividad.filter((r) => r.rama === rama);
  const remotos = reportes.filter((r) => !r.local || n === undefined);
  const total = (n ?? 0) + remotos.reduce((suma, r) => suma + r.archivos.length, 0);
  const conocido = n !== undefined || remotos.length > 0;
  const enEspera = esTareaEnEspera(tarea);
  const padre = tareas.find((t) => t.id === tarea.tarea_padre_id);
  const quien = (enTauri() ? correoLocal : (enEspera ? padre?.asignado_a : tarea.asignado_a)) ?? null;
  const duena = tareas.find((t) => t.rama_asociada === rama);
  const conHijos = !!duena && tareas.some((t) => t.tarea_padre_id === duena.id && !t.eliminada);
  const espera = enEspera ? tarea : tareas.find((t) => t.tarea_padre_id === duena?.id && esTareaEnEspera(t) && !t.eliminada);
  // En una rama con subtareas solo se puede crear la rama si existe su "En espera".
  const crearRama = conHijos;
  const motivoDescarte = operando ? 'Ya hay una operación de cambios en curso' : errorPendientes ? 'Actualiza los cambios pendientes antes de descartar' : motivoNoDescartarPendientes(usuario, tarea, tareas, ramaWorkspace);
  const motivoRemoto = 'Este reporte pertenece a otro equipo. Sus cambios solo pueden descartarse desde ese equipo.';
  const quePasa = crearRama
    ? `Es la rama de ${duena!.id}, que tiene subtareas: aquí no se hace check-in. Crea una rama con nombre, detalles y tipo; ${
        enEspera ? 'esta "En espera"' : 'su "En espera"'
      } pasa a ser esa subtarea y los cambios se van con ella.`
    : 'Al hacer check-in pasan a los check-ins de la rama.';
  const guardarEspera = () => {
    if (espera) crearRamaDesdeEspera(espera.id, { titulo: mensaje.trim(), detalles: descripcion.trim(), tipo });
    cerrar();
  };
  const cerrar = () => {
    setAbierto(false);
    setConfirmarNivel(false);
    setMensaje('');
    setDescripcion('');
  };
  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
        <dt className="text-xs font-semibold text-muted">⇡ Pending changes ({!conocido ? '…' : total})</dt>
        {n !== undefined && n > 0 && <span title={motivoDescarte ?? 'Descarta todos los cambios locales confirmados de esta rama'} tabIndex={motivoDescarte ? 0 : undefined}>
          <button type="button" className="btn-ghost btn-sm text-red-300 disabled:pointer-events-none disabled:opacity-40" disabled={!!motivoDescarte}
            onClick={() => setDescarte({ ruta: null })}>Descartar todos los locales</button>
        </span>}
      </div>
      {errorPendientes ? (
        <p className="text-[12px] text-warn">No se pudieron consultar los cambios locales. <button type="button" className="underline" onClick={() => void refrescarPendientes()}>Reintentar</button></p>
      ) : n === undefined && remotos.length === 0 ? (
        <p className="text-[12px] text-muted">Sin información de cambios locales para esta rama. <button type="button" className="underline" onClick={() => void refrescarPendientes()}>Actualizar</button></p>
      ) : n !== undefined && n > 0 ? (
        <div
          onClick={() => setAbierto(true)}
          className="cursor-pointer rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 transition hover:bg-amber-500/20"
        >
          <div className="flex items-center gap-2 text-[12px] text-amber-200">
            {quien && <Avatar email={quien} size={20} />}
            <span>
              <IconoEnLinea nombre="lapiz" />{quien ? <b>{quien.split('@')[0]}</b> : 'Alguien'} está trabajando:{' '}
              {n === 1 ? '1 cambio sin check-in' : `${n} cambios sin check-in`}
            </span>
          </div>
          <p className="mt-1 text-[11px] text-muted">{quePasa}</p>
        </div>
      ) : n === 0 && remotos.length === 0 ? (
        <p className="text-[12px] text-faint">No hay cambios sin check-in en esta rama.</p>
      ) : null}
      {!errorPendientes && n !== undefined && n > 0 && <ArchivosPendientes archivos={archivosLocales[rama] ?? []} onDescartar={archivo => setDescarte({ ruta: archivo.ruta })} motivoNoDescartar={motivoDescarte} />}
      {remotos.map((reporte) => <div key={`${reporte.usuario}:${reporte.origen}`} className="mt-3 rounded-lg border border-border bg-surface-2/50 p-3">
        <div className="flex items-center gap-2 text-[12px] text-text">
          <Avatar email={reporte.usuario} size={20} />
          <span><b>{reporte.usuario.split('@')[0]}</b> · {reporte.archivos.length} cambios reportados</span>
        </div>
        <p className="mt-1 text-[10px] text-muted">Último reporte: <time dateTime={reporte.observado_en}>{new Date(reporte.observado_en).toLocaleString()}</time></p>
        {reporte.archivos.length > 0 ? <ArchivosPendientes archivos={reporte.archivos} motivoNoDescartar={reporte.local ? 'Abre esta rama en el workspace de este equipo para descartar sus cambios actuales.' : motivoRemoto} /> : <p className="mt-2 text-[12px] text-faint">Sin cambios pendientes en este reporte.</p>}
      </div>)}
      {descarte && <DescartarPendientesModal tarea={tarea} ruta={descarte.ruta} onClose={() => setDescarte(null)} />}
      {abierto &&
        !crearRama && <HacerCheckinModal tarea={tarea} rama={rama} onClose={cerrar} />}
      {abierto && crearRama &&
        n !== undefined && n > 0 &&
        portal(
          <Modal
            open={!confirmarNivel}
            onClose={cerrar}
            title="⇡ Pending changes"
            subtitle={`${n === 1 ? '1 cambio' : `${n} cambios`} sin check-in en ${rama}`}
            size="md"
            footer={
              <div className="flex w-full items-center justify-end gap-2">
                <button
                  type="button"
                  className="btn-outline btn-sm"
                  onClick={() => {
                    abrirEnUnity(tarea.id, rama);
                    cerrar();
                  }}
                >
                  <Icono nombre="unity" className="h-4 w-4" /> Abrir en Unity
                </button>
                <button
                  type="button"
                  className="btn-primary btn-sm"
                  disabled={!mensaje.trim() || (crearRama && !espera)}
                  onClick={() => {
                    setConfirmarNivel(true);
                  }}
                >
                  {crearRama ? <><Icono nombre="branches" className="h-3.5 w-3.5" sinColor /> Crear rama</> : '⇡ Hacer check-in'}
                </button>
              </div>
            }
          >
            <div className="space-y-3 text-sm">
              <dl className="grid grid-cols-2 gap-3">
                <div className="col-span-2 min-w-0">
                  <dt className="text-xs text-faint">Rama</dt>
                  <dd className="break-all font-mono text-text">{rama}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Quién trabaja</dt>
                  <dd className="text-text">{quien ?? '—'}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Cambios sin check-in</dt>
                  <dd className="text-text">{n}</dd>
                </div>
                <div>
                  <dt className="text-xs text-faint">Archivos</dt>
                  <dd><ArchivosPendientes archivos={archivosLocales[rama] ?? []} /></dd>
                </div>
              </dl>
              <p className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-[12px] text-amber-200">{quePasa}</p>
              <label className="block">
                <span className="mb-1 block text-xs text-faint">{crearRama ? 'Nombre de la rama (título de la subtarea)' : 'Título'}</span>
                <input
                  className="input"
                  value={mensaje}
                  onChange={(e) => setMensaje(e.target.value)}
                  placeholder={crearRama ? 'Qué es este trabajo' : 'Qué cambiaste, en una línea'}
                  autoFocus
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-faint">{crearRama ? 'Detalles' : 'Descripción'}</span>
                <textarea
                  className="input min-h-[72px] resize-y"
                  value={descripcion}
                  onChange={(e) => setDescripcion(e.target.value)}
                  placeholder="Detalles del cambio (opcional)"
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-faint">Tipo</span>
                <select className="input" value={tipo} onChange={(e) => setTipo(e.target.value as TipoTarea)}>
                  {TIPOS_TAREA.map((t) => (
                    <option key={t} value={t}>
                      {t}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          </Modal>
        )}
      {duena &&
        portal(
          <ConfirmarSubtarea
            open={confirmarNivel}
            padre={duena}
            titulo={mensaje.trim()}
            onClose={() => setConfirmarNivel(false)}
            onConfirm={guardarEspera}
          />
        )}
    </div>
  );
}
