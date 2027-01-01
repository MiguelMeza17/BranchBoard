import { useCallback, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { api, enTauri, mensajeDeError } from '../lib/api';
import { puedeTomarTarea } from '../lib/permisos';
import {
  claseDe, clasesDeTarea, EXTENSIONES, fuenteDeAssets, motivoSinAsignar, NOMBRE_CLASE, tamanoLegible,
  type Borrador, type ElementoAssets, type Recorte,
} from '../lib/recursos';
import { registrarEjemplo } from '../lib/recursosEjemplo';
import { useEscape } from '../lib/useEscape';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';
import { ConfirmLock } from './ConfirmLock';
import { EditorRecurso } from './EditorRecurso';
import { Icono } from './Icono';
import { Modal } from './Modal';
import { PanelAssets } from './PanelAssets';
import { VistaRecurso } from './VistaRecurso';

const CLAVE_ALTO = 'bb-alto-recurso';
const ALTO = { min: 140, max: 640 };

/** Aviso al cerrar los detalles con archivos elegidos que no se guardaron, o al descartar uno editado. */
export function DescartarBorradores({ borradores, accion = 'Cerrar sin guardar', onSeguir, onDescartar }: {
  borradores: Borrador[];
  accion?: string;
  onSeguir: () => void;
  onDescartar: () => void;
}) {
  const cuantos = borradores.length;
  const editado = borradores.some((b) => b.texto !== null);
  useEscape(onSeguir);
  return createPortal(
    <Modal open onClose={onSeguir} size="sm" title={cuantos === 1 ? 'Tienes un archivo sin enviar' : `Tienes ${cuantos} archivos sin enviar`}
      footer={<>
        <button type="button" className="btn-ghost btn-sm" onClick={onDescartar}>{accion}</button>
        <button type="button" className="btn-primary btn-sm" autoFocus onClick={onSeguir}>Seguir aquí</button>
      </>}>
      <p className="text-sm text-muted">
        {cuantos === 1 ? 'No se guarda en el proyecto ni queda incluido en la tarea' : 'No se guardan en el proyecto ni quedan incluidos en la tarea'}
        {editado ? ', y se pierden los cambios que le hiciste al código' : ''}. {cuantos === 1 ? 'El archivo de tu PC no cambia.' : 'Los archivos de tu PC no cambian.'}
      </p>
    </Modal>,
    document.body,
  );
}

/**
 * Archivos de la tarea (siempre opcionales): elegir o soltar → verlos y recortarlos → "Enviar" → carpeta de
 * Assets. Se guardan en la carpeta del proyecto de este equipo; al equipo llegan con "Enviar cambios".
 */
export function AsignarRecurso({ tarea, borradores, setBorradores }: {
  tarea: Tarea;
  borradores: Borrador[];
  setBorradores: (f: (b: Borrador[]) => Borrador[]) => void;
}) {
  const clases = clasesDeTarea(tarea.tipo);
  const correo = useStore((s) => s.currentEmail);
  const rol = useStore((s) => s.currentUser().rol);
  const tareas = useStore((s) => s.tareas);
  const ramaActual = useStore((s) => s.ramaWorkspace);
  const versionDatos = useStore((s) => s.versionDatos);
  const abrirEnUnity = useStore((s) => s.abrirEnUnity);
  const tomarTarea = useStore((s) => s.tomarTarea);
  const showToast = useStore((s) => s.showToast);
  const input = useRef<HTMLInputElement>(null);
  const [arrastrando, setArrastrando] = useState(false);
  const [actual, setActual] = useState(0);
  const [panel, setPanel] = useState(false);
  const [descartando, setDescartando] = useState(false);
  const [tomando, setTomando] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [guardados, setGuardados] = useState<ElementoAssets[]>([]);
  const [abierto, setAbierto] = useState<string | null>(null);
  const [vez, setVez] = useState(0);
  const [alto, setAlto] = useState(() => Math.min(ALTO.max, Math.max(ALTO.min, Number(localStorage.getItem(CLAVE_ALTO)) || 260)));
  useEffect(() => localStorage.setItem(CLAVE_ALTO, String(alto)), [alto]);

  const conSubtareas = tareas.some((t) => t.tarea_padre_id === tarea.id && !t.eliminada);
  const motivo = motivoSinAsignar(tarea, { correo, conSubtareas, ramaActual, escritorio: enTauri() });
  const indice = Math.min(actual, borradores.length - 1);
  const borrador = borradores[indice];
  const puede = !motivo;
  const { uno, icono } = NOMBRE_CLASE[clases[0]];
  const nombres = clases.map((c) => NOMBRE_CLASE[c].uno).join(' o ');

  useEffect(() => {
    let vivo = true;
    if (!tarea.rama_asociada) { setGuardados([]); return; }
    // Sin carpeta en este equipo o sin conexión no hay nada que mostrar: el resto del detalle sigue igual.
    api.recursosDeTarea(tarea.id).then((l) => vivo && setGuardados(l)).catch(() => vivo && setGuardados([]));
    return () => { vivo = false; };
  }, [tarea.id, tarea.rama_asociada, ramaActual, versionDatos, vez]);

  const entrar = useCallback(async (rutas: string[]) => {
    if (!rutas.length) return;
    setError(null);
    const buenos: Borrador[] = [];
    const malos: string[] = [];
    // De a uno: que un archivo no sirva no impide asignar los demás.
    for (const ruta of rutas) {
      try {
        const [archivo] = await api.revisarRecursos([ruta], clasesDeTarea(tarea.tipo));
        buenos.push({ archivo, recorte: null, texto: null });
      } catch (e) {
        malos.push(mensajeDeError(e));
      }
    }
    setBorradores((b) => [...b, ...buenos.filter((n) => !b.some((x) => x.archivo.origen === n.archivo.origen))]);
    if (buenos.length) setAbierto(null);
    if (malos.length) setError(malos.join('\n'));
  }, [tarea.tipo, setBorradores]);

  // En la app, Windows entrega las rutas de lo que se suelta en la ventana; en el navegador, los archivos.
  const atiende = puede && !panel;
  useEffect(() => {
    if (!enTauri() || !atiende) return;
    let quitar: (() => void) | undefined;
    let vivo = true;
    void getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (p.type === 'enter' || p.type === 'over') setArrastrando(true);
      else setArrastrando(false);
      if (p.type === 'drop') void entrar(p.paths);
    }).then((fn) => (vivo ? (quitar = fn) : fn())).catch((e) => showToast(mensajeDeError(e), 'danger'));
    return () => { vivo = false; quitar?.(); setArrastrando(false); };
  }, [atiende, entrar, showToast]);

  const elegir = async () => {
    if (!enTauri()) return input.current?.click();
    try {
      await entrar((await api.elegirArchivos(`Asignar ${nombres}`, clases.flatMap((c) => EXTENSIONES[c]))) ?? []);
    } catch (e) {
      setError(mensajeDeError(e));
    }
  };
  const soltar = (fs: FileList | null) => {
    if (!enTauri() && fs) void entrar(Array.from(fs).map(registrarEjemplo));
  };
  const cambiar = (c: Partial<Borrador>) => setBorradores((b) => b.map((x, i) => (i === indice ? { ...x, ...c } : x)));
  const quitar = () => setBorradores((b) => b.filter((_, i) => i !== indice));
  const guardado = (ruta: string) => {
    if (borradores.length === 1) setPanel(false);
    quitar();
    setAbierto(ruta);
    setVez((n) => n + 1);
    void useStore.getState().refrescarRamaWorkspace();
    showToast('Guardado en tu PC. Para compartirlo usa "Enviar cambios".');
  };

  if (motivo && !motivo.accion && !guardados.length) return null;
  const puedeTomar = motivo?.accion === 'tomar' && puedeTomarTarea(rol, tarea, tareas);
  return (
    <section
      aria-label="Archivos de la tarea"
      className={`min-w-0 overflow-hidden rounded-xl border bg-surface transition ${arrastrando && atiende ? 'border-primary ring-2 ring-primary/40' : 'border-border'}`}
      onDragOver={(e) => { e.preventDefault(); if (atiende) setArrastrando(true); }}
      onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as globalThis.Node)) setArrastrando(false); }}
      onDrop={(e) => { e.preventDefault(); setArrastrando(false); if (atiende) soltar(e.dataTransfer.files); }}
    >
      <input ref={input} type="file" multiple className="hidden" accept={clases.flatMap((c) => EXTENSIONES[c]).map((x) => `.${x}`).join(',')}
        onChange={(e) => { soltar(e.target.files); e.target.value = ''; }} />
      <div className="flex min-h-10 flex-wrap items-center gap-2 border-b border-border px-3 py-1.5">
        <h3 className="flex-1 text-xs font-semibold text-muted">Archivos <span className="font-normal text-faint">· opcional</span></h3>
        {(borrador ? borrador.archivo.clase !== 'audio' : abierto) && (
          <label className="flex items-center gap-1.5 text-[11px] text-faint">
            Tamaño
            <input type="range" className="deslizador w-20" aria-label="Tamaño de la vista" {...ALTO} value={alto} onChange={(e) => setAlto(Number(e.target.value))} />
          </label>
        )}
        {puede && (borrador || guardados.length > 0) && <button type="button" className="btn-ghost btn-sm" onClick={() => void elegir()}><Icono nombre="mas" className="h-3.5 w-3.5" sinColor /> Otro</button>}
      </div>

      {borrador ? (
        <div>
          {borradores.length > 1 && (
            <div className="flex flex-wrap gap-1 border-b border-border p-2" role="group" aria-label="Sin enviar">
              {borradores.map((b, i) => (
                <button key={b.archivo.origen} type="button" aria-pressed={i === indice} onClick={() => setActual(i)}
                  className={`max-w-40 truncate rounded-md px-2 py-1 text-[11px] ${i === indice ? 'bg-primary-soft text-text' : 'bg-surface-2 text-muted hover:text-text'}`}>{b.archivo.nombre}</button>
              ))}
            </div>
          )}
          <EditorRecurso key={borrador.archivo.origen} borrador={borrador} junto={borradores.filter((b) => b !== borrador)} altura={alto}
            onRecorte={(recorte) => cambiar({ recorte })} onTexto={(texto) => cambiar({ texto })} />
          <div className="flex flex-wrap items-center gap-2 border-t border-border p-2">
            <span className="min-w-0 flex-1 basis-32 truncate text-xs text-text" title={borrador.archivo.nombre}>
              {borrador.archivo.nombre} <span className="text-faint">· {tamanoLegible(borrador.archivo.tamano)}{borrador.texto !== null ? ' · editado' : ''}</span>
            </span>
            <span className="text-[11px] text-faint">Se guarda en tu PC</span>
            <button type="button" className="btn-ghost btn-sm" onClick={() => (borrador.texto !== null ? setDescartando(true) : quitar())}>Descartar</button>
            <button type="button" className="btn-primary btn-sm" disabled={!puede} title={motivo?.texto} onClick={() => setPanel(true)}>Enviar</button>
          </div>
        </div>
      ) : puede ? (
        arrastrando || !guardados.length ? (
          <div className="flex flex-col items-center gap-2 px-4 py-6 text-center">
            <Icono nombre={icono} className="h-9 w-9" />
            <p className="text-xs text-muted">{arrastrando ? 'Suelta aquí' : `Arrastra aquí ${clases.length > 1 ? `un ${nombres}` : uno === 'imagen' ? 'una imagen' : `un ${uno}`}`}</p>
            {!arrastrando && <button type="button" className="btn-outline btn-sm" onClick={() => void elegir()}>Asignar {nombres}</button>}
          </div>
        ) : null
      ) : motivo?.accion && (
        <div className="flex flex-col items-center gap-2 px-4 py-5 text-center">
          <Icono nombre={icono} className="h-8 w-8 opacity-60" />
          <p className="max-w-xs text-xs text-muted">{motivo.texto}</p>
          {puedeTomar && <button type="button" className="btn-outline btn-sm" onClick={() => setTomando(true)}>Tomar tarea</button>}
          {motivo.accion === 'abrir' && <button type="button" className="btn-outline btn-sm" onClick={() => abrirEnUnity(tarea.id, tarea.rama_asociada!)}><Icono nombre="unity" className="h-4 w-4" /> Abrir en Unity</button>}
        </div>
      )}
      {error && <p role="alert" className="whitespace-pre-wrap break-words border-t border-danger/40 bg-danger/10 p-3 text-xs text-red-300">{error}</p>}

      {guardados.length > 0 && (
        <ul className={`divide-y divide-border/60 ${borrador || arrastrando ? 'border-t border-border' : ''}`}>
          {guardados.map((g) => (
            <li key={g.ruta}>
              <button type="button" aria-expanded={abierto === g.ruta} onClick={() => setAbierto(abierto === g.ruta ? null : g.ruta)}
                className="flex w-full items-center gap-2 px-3 py-2 text-left text-xs hover:bg-surface-2">
                <Icono nombre={NOMBRE_CLASE[claseDe(g.nombre)!].icono} className="h-4 w-4 shrink-0" />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-text">{g.nombre}</span>
                  <span className="block truncate text-[10px] text-faint">{g.ruta.slice(0, g.ruta.lastIndexOf('/'))} · {tamanoLegible(g.tamano)}</span>
                </span>
                <span className="shrink-0 text-faint">{abierto === g.ruta ? 'Ocultar' : 'Ver'}</span>
              </button>
              {abierto === g.ruta && <div className="border-t border-border"><VistaRecurso fuente={fuenteDeAssets(g)} altura={alto} /></div>}
            </li>
          ))}
        </ul>
      )}

      {panel && borrador && (
        <PanelAssets tareaId={tarea.id} borrador={borrador} faltan={borradores.length - 1} clases={clases} onGuardado={guardado} onClose={() => setPanel(false)} />
      )}
      {descartando && borrador && (
        <DescartarBorradores borradores={[borrador]} accion="Descartar" onSeguir={() => setDescartando(false)} onDescartar={() => { setDescartando(false); quitar(); }} />
      )}
      {tomando && createPortal(
        <ConfirmLock open onClose={() => setTomando(false)} title="Tomar tarea" tone="primary" palabra="asignar" confirmLabel="Tomar y crear rama"
          description="Al tomar la tarea se crea su rama y tu carpeta del proyecto pasa a ella."
          onConfirm={() => {
            setTomando(false);
            void tomarTarea(tarea.id, correo).then((ok) => ok && showToast('Rama creada y tu carpeta ya está en ella — ¡listo para trabajar!'));
          }} />,
        document.body,
      )}
    </section>
  );
}
