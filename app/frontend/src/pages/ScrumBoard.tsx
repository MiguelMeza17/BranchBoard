import { useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate, useSearchParams } from 'react-router-dom';
import {
  DndContext,
  DragOverlay,
  PointerSensor,
  useDraggable,
  useDroppable,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragStartEvent,
} from '@dnd-kit/core';
import { progresoDe, useStore, LIMITE_REAPERTURAS, puedeReabrir } from '../store/useStore';
import { type EstadoTarea, type Tarea } from '../types';
import { estadoMeta, tipoMeta } from '../lib/ui';
import { esLiderOAdmin, puedeTomarTarea, tareaVisibleEnTableroPrincipal } from '../lib/permisos';
import { perteneceA } from '../lib/planificacion';
import { TaskCard, type EstadoVisual } from '../components/TaskCard';
import { esTareaRoja } from '../components/CambiosDirectos';
import { PageHeader, EstadoBadge, Avatar } from '../components/primitives';
import { ConfirmLock } from '../components/ConfirmLock';
import { TerminarRevisionModal } from '../components/TerminarRevisionModal';
import { BorrarProgresoModal } from '../components/BorrarProgresoModal';
import { ConfirmarSaltoModal } from '../components/ConfirmarSaltoModal';
import { Modal } from '../components/Modal';
import { DetalleTareaModal } from '../components/DetalleTareaModal';
import { CrearTareaModal } from '../components/CrearTareaModal';
import { Icono } from '../components/Icono';
import { alSoltarEnPestana, columnaDeDestino, PestanasEstado, UNA_COLUMNA } from '../components/PestanasEstado';
import { useMediaQuery } from '../lib/useMediaQuery';
import { conAlfa } from '../lib/tema';

// Columnas del tablero: "Sin asignar" no es un estado real de la tarea — es un
// recorte puramente visual de "por hacer" (sin dueño vs ya tomada por alguien).
type ColVisual = 'sin-asignar' | EstadoTarea;

const COLUMNAS: { id: ColVisual; label: string; dot: string; bg: string; border: string; dashed?: boolean }[] = [
  { id: 'sin-asignar', label: 'Sin asignar', dot: 'var(--t-gris-claro)', bg: 'bg-slate-500/5', border: 'border-slate-500/25', dashed: true },
  { id: 'por hacer', ...estadoMeta['por hacer'] },
  {
    id: 'en producción',
    ...estadoMeta['en producción'],
    bg: 'bg-[color:var(--col-prod)]',
    border: 'border-[color:var(--col-prod-borde)]',
  },
  { id: 'en revisión', ...estadoMeta['en revisión'] },
  { id: 'terminada', ...estadoMeta['terminada'] },
];

function DraggableCard({
  tarea,
  childCount,
  onOpenFolder,
  onOpenDetalle,
  tipoResumen,
  onOpenTipo,
  estadoResumen,
  footer,
  ocultarResponsable,
  disabled,
  resaltada,
  atenuada,
}: {
  resaltada?: boolean;
  /** En la vista de un backlog: la tarea está ocupada por un sprint (se ve en gris). */
  atenuada?: boolean;
  tarea: Tarea;
  childCount: number;
  onOpenFolder?: () => void;
  onOpenDetalle?: () => void;
  tipoResumen?: { tipo: Tarea['tipo']; count: number }[];
  onOpenTipo?: (tipo: Tarea['tipo']) => void;
  estadoResumen?: { estado: EstadoVisual; count: number }[];
  footer?: React.ReactNode;
  ocultarResponsable?: boolean;
  disabled?: boolean;
}) {
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({ id: tarea.id, disabled });
  return (
    <div
      ref={setNodeRef}
      id={`scrum-tarea-${tarea.id}`}
      className={`aparece rounded-xl transition-shadow duration-300 ${isDragging ? 'opacity-40' : atenuada ? 'opacity-50 grayscale' : ''}`}
      style={resaltada ? { boxShadow: '0 0 0 2px rgb(99 102 241 / 0.8), 0 0 18px 4px rgb(99 102 241 / 0.45)' } : undefined}
    >
      <TaskCard
        tarea={tarea}
        childCount={childCount}
        onOpenFolder={onOpenFolder}
        onOpenDetalle={onOpenDetalle}
        tipoResumen={tipoResumen}
        onOpenTipo={onOpenTipo}
        estadoResumen={estadoResumen}
        footer={footer}
        dragHandleProps={{ ...attributes, ...listeners }}
        ocultarResponsable={ocultarResponsable}
      />
    </div>
  );
}

function Column({
  col,
  droppableId,
  children,
  count,
}: {
  col: (typeof COLUMNAS)[number];
  droppableId: string;
  children: React.ReactNode;
  count: number;
}) {
  const { setNodeRef, isOver } = useDroppable({ id: droppableId });
  return (
    <div className="flex min-w-0 flex-1 flex-col sm:min-w-[280px]">
      <div className="mb-3 hidden items-center justify-between px-1 sm:flex">
        <div className="flex items-center gap-2">
          <span className="h-2.5 w-2.5 rounded-full" style={{ background: col.dot }} />
          <span className="text-sm font-semibold text-text">{col.label}</span>
          <span className="rounded-full bg-surface-3 px-2 py-0.5 text-xs text-muted">{count}</span>
        </div>
      </div>
      <div
        ref={setNodeRef}
        className={`acotado escalonado flex-1 space-y-3 rounded-2xl border p-2 transition-colors sm:p-3 ${col.bg} ${
          col.dashed ? 'border-dashed' : ''
        } ${isOver ? 'border-primary ring-2 ring-primary/30' : col.border}`}
        style={{ minHeight: 200 }}
      >
        {children}
      </div>
    </div>
  );
}

export function ScrumBoard() {
  const navigate = useNavigate();
  // Filtro por sprint o backlog (?sprint=<id>, al lado de "Todas / Mis tareas"): solo sus tareas (las
  // del sprint y sus subtareas). Planificación abre el tablero con uno ya elegido.
  const [params, setParams] = useSearchParams();
  const sprintId = params.get('sprint') ?? undefined;
  const location = useLocation();
  const user = useStore((s) => s.currentUser());
  const tareasAll = useStore((s) => s.tareas);
  const cargarTareas = useStore((s) => s.cargarTareas);
  const versionDatos = useStore((s) => s.versionDatos);
  const moverTarea = useStore((s) => s.moverTarea);
  const tomarTarea = useStore((s) => s.tomarTarea);
  const desasignarTarea = useStore((s) => s.desasignarTarea);
  const autorizarMerge = useStore((s) => s.autorizarMerge);
  const reabrirTarea = useStore((s) => s.reabrirTarea);
  const puedeAvanzar = useStore((s) => s.puedeAvanzar);
  const crearTareaConSubtareas = useStore((s) => s.crearTareaConSubtareas);
  const sprints = useStore((s) => s.sprints);
  const showToast = useStore((s) => s.showToast);

  const cargarSprints = useStore((s) => s.cargarSprints);
  useEffect(() => {
    void cargarTareas();
    void cargarSprints();
  }, [cargarTareas, cargarSprints, versionDatos]);

  // Navegación tipo carpeta. Va en la dirección (?dentro=<id>) para que "Volver" regrese a la misma tarea.
  const dentro = params.get('dentro');
  const focusId = dentro && tareasAll.some((t) => t.id === dentro && !t.eliminada) ? dentro : null;
  const setFocusId = (id: string | null, alLlegar = false) => {
    if (id === dentro) return;
    const nuevos = new URLSearchParams(params);
    if (id) nuevos.set('dentro', id);
    else nuevos.delete('dentro');
    setParams(nuevos, alLlegar ? { replace: true, state: location.state } : undefined);
  };
  // Llegada desde otra pantalla (ej. el ID en Lista de tareas): abre la carpeta donde está la tarea,
  // hace scroll hasta ella y la resalta un momento.
  const [resaltada, setResaltada] = useState<string | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [pendingMove, setPendingMove] = useState<{ id: string; to: EstadoTarea } | null>(null);
  const [salto, setSalto] = useState<{ id: string; to: EstadoTarea } | null>(null);
  const [reabrirId, setReabrirId] = useState<string | null>(null);
  const [borrarProgresoId, setBorrarProgresoId] = useState<string | null>(null);
  const [tomarId, setTomarId] = useState<string | null>(null);
  const [mostrarTomarModal, setMostrarTomarModal] = useState(false);
  const [showCrear, setShowCrear] = useState(false);
  const [modoForzadoCrear, setModoForzadoCrear] = useState<'general' | 'especifica'>('especifica');
  const [detalle, setDetalle] = useState<Tarea | null>(null);
  const [ocultas, setOcultas] = useState<Set<ColVisual>>(new Set());
  // Ventana delgada: una sola columna, la de la pestaña elegida.
  const unaColumna = useMediaQuery(UNA_COLUMNA);
  const [pestana, setPestana] = useState<ColVisual>('en producción');
  const seVe = (id: ColVisual) => (unaColumna ? id === pestana : !ocultas.has(id));
  const [soloMias, setSoloMias] = useState(false);
  const [busqueda, setBusqueda] = useState('');
  const [bloqueado, setBloqueado] = useState(false); // bloquea la UI mientras la tarjeta termina de acomodarse

  // El arrastre empieza al mover 12px con el botón presionado (antes 6): un click con un pequeño
  // movimiento sin querer ya no se toma como arrastre y sí abre los detalles.
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 12 } }));


  const sprintActual = useStore((s) => (sprintId ? s.sprints.find((sp) => sp.id === sprintId) : undefined));
  const visibles = useMemo(() => {
    const base = tareasAll.filter((t) => !t.eliminada && tareaVisibleEnTableroPrincipal(t, user));
    if (!sprintId || !sprintActual) return base;
    // De un sprint o backlog: la tarea está en él, o alguno de sus ancestros lo está (sus subtareas van con ella).
    const porId = new Map(tareasAll.map((t) => [t.id, t]));
    const enSprint = (t: Tarea): boolean => {
      for (let cur: Tarea | undefined = t; cur; cur = cur.tarea_padre_id ? porId.get(cur.tarea_padre_id) : undefined) {
        if (perteneceA(cur, sprintActual)) return true;
      }
      return false;
    };
    return base.filter(enSprint);
  }, [tareasAll, user, sprintId, sprintActual]);
  // Raíz del tablero: sin padre, o con un padre que no está en este tablero (ej. una subtarea que
  // está en el sprint aunque su padre no).
  const idsVisibles = useMemo(() => new Set(visibles.map((t) => t.id)), [visibles]);
  const esRaiz = (t: Tarea) => !t.tarea_padre_id || !idsVisibles.has(t.tarea_padre_id);

  const childrenCount = (id: string) => visibles.filter((t) => t.tarea_padre_id === id).length;

  // Recorre todo el subárbol (hijas, nietas, etc.) de una tarea.
  const descendientes = (id: string): Tarea[] => {
    const directos = visibles.filter((t) => t.tarea_padre_id === id);
    return directos.flatMap((d) => [d, ...descendientes(d.id)]);
  };

  // Resumen de tipos que contiene por dentro una tarea con subtareas (para los íconos-botón).
  const tipoResumenDe = (id: string) => {
    const desc = descendientes(id);
    const orden: string[] = [];
    const conteo = new Map<string, number>();
    const primeraDeCadaTipo = new Map<string, Tarea>();
    for (const d of desc) {
      if (!conteo.has(d.tipo)) {
        orden.push(d.tipo);
        primeraDeCadaTipo.set(d.tipo, d);
      }
      conteo.set(d.tipo, (conteo.get(d.tipo) ?? 0) + 1);
    }
    return {
      resumen: orden.map((tipo) => ({ tipo: tipo as Tarea['tipo'], count: conteo.get(tipo)! })),
      primeraDeCadaTipo,
    };
  };

  // Cuántas subtareas directas (las que se ven al abrir la carpeta) hay en cada estado,
  // en el orden de las columnas.
  const estadoResumenDe = (id: string) => {
    const desc = visibles.filter((t) => t.tarea_padre_id === id);
    return COLUMNAS.map(({ id: col }) => ({
      estado: (col === 'sin-asignar' ? 'sin asignar' : col) as EstadoVisual,
      count: desc.filter((d) =>
        col === 'sin-asignar'
          ? d.estado === 'por hacer' && !d.asignado_a
          : d.estado === col && (col !== 'por hacer' || !!d.asignado_a)
      ).length,
    })).filter((r) => r.count > 0);
  };

  // Ícono-botón: abre esa categoría (tablero Scrum de ese tipo) y resalta la subtarea puntual.
  const abrirTipoEspecifico = (id: string, tipo: Tarea['tipo']) => {
    const { primeraDeCadaTipo } = tipoResumenDe(id);
    const match = primeraDeCadaTipo.get(tipo as string);
    navigate(`/categorias/${encodeURIComponent(tipo)}`, {
      state: match ? { focusTareaId: match.id } : undefined,
    });
  };

  // Navegación tipo explorador de carpetas — solo las subtareas van en las columnas;
  // la tarea padre se muestra aparte (franja de contexto), nunca mezclada como otra tarjeta más.
  const nivelActual = useMemo(() => {
    if (!focusId) return visibles.filter(esRaiz);
    return visibles.filter((t) => t.tarea_padre_id === focusId);
  }, [visibles, focusId]);

  useEffect(() => {
    const focusTareaId = (location.state as { focusTareaId?: string } | null)?.focusTareaId;
    if (!focusTareaId) return;
    const t = tareasAll.find((x) => x.id === focusTareaId);
    if (!t) return;
    setFocusId(t.tarea_padre_id, true);
    setPestana(t.estado === 'por hacer' && !t.asignado_a ? 'sin-asignar' : t.estado);
    setResaltada(focusTareaId);
    const scroll = setTimeout(
      () => document.getElementById(`scrum-tarea-${focusTareaId}`)?.scrollIntoView({ behavior: 'smooth', block: 'center' }),
      60
    );
    const apagar = setTimeout(() => setResaltada(null), 1600);
    return () => {
      clearTimeout(scroll);
      clearTimeout(apagar);
    };
    // Solo al llegar con un destino nuevo, no cada vez que cambian las tareas.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location.state]);

  const tareaEnFoco = useMemo(
    () => (focusId ? tareasAll.find((t) => t.id === focusId) ?? null : null),
    [focusId, tareasAll]
  );

  const breadcrumb = useMemo(() => {
    const crumbs: Tarea[] = [];
    let cur = focusId;
    while (cur) {
      const t = tareasAll.find((x) => x.id === cur);
      if (!t) break;
      crumbs.unshift(t);
      cur = t.tarea_padre_id;
    }
    return crumbs;
  }, [focusId, tareasAll]);

  // "Todas las tareas" vs "Mis tareas" (asignadas a mí) dentro del nivel actual de la carpeta.
  const nivelFiltrado = useMemo(() => {
    const base = soloMias ? nivelActual.filter((t) => t.asignado_a === user.email) : nivelActual;
    const normalizar = (texto: string) => texto.normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().toLowerCase();
    const termino = normalizar(busqueda);
    return termino ? base.filter((t) => normalizar(t.titulo).includes(termino)) : base;
  }, [nivelActual, soloMias, user.email, busqueda]);

  // Al nivel raíz (sin carpeta abierta), el tablero se divide en dos:
  // "Tareas generales" (tienen subtareas) y "Tareas individuales" (no tienen ninguna).
  const generales = useMemo(
    () => (!focusId ? nivelFiltrado.filter((t) => childrenCount(t.id) > 0) : []),
    [nivelFiltrado, focusId, visibles]
  );
  const individuales = useMemo(
    () => (!focusId ? nivelFiltrado.filter((t) => childrenCount(t.id) === 0) : []),
    [nivelFiltrado, focusId, visibles]
  );

  // "Sin asignar" y "Por hacer" recortan el mismo estado real ('por hacer') según si tiene dueño.
  // Mientras el modal "Tomar tarea" está abierto (tomarId), esa tarjeta se muestra ya en
  // "Por hacer" de forma optimista — si se cancela, el dato real no cambió y vuelve sola.
  const porColumnaVisualDe = (items: Tarea[], col: ColVisual): Tarea[] => {
    if (col === 'sin-asignar')
      return items.filter((t) => t.estado === 'por hacer' && !t.asignado_a && t.id !== tomarId);
    if (col === 'por hacer')
      return items.filter((t) => (t.estado === 'por hacer' && !!t.asignado_a) || t.id === tomarId);
    return items.filter((t) => t.estado === col);
  };

  const toggleColumna = (id: ColVisual) =>
    setOcultas((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  function onDragStart(e: DragStartEvent) {
    setActiveId(String(e.active.id));
  }

  function onDragEnd(e: DragEndEvent) {
    setActiveId(null);
    const id = String(e.active.id);
    if (!e.over) return;
    const overId = String(e.over.id);
    const toCol = columnaDeDestino(overId) as ColVisual;
    if (!COLUMNAS.some((c) => c.id === toCol)) return;
    const tarea = tareasAll.find((t) => t.id === id);
    if (!tarea) return;

    // "Sin asignar" es visual: soltar aquí libera la tarea, no es un estado real.
    if (toCol === 'sin-asignar') {
      if (tarea.estado === 'por hacer' && !tarea.asignado_a) return; // ya estaba ahí
      desasignarTarea(id);
      return;
    }

    // Colaborador externo: solo tareas individuales (ni grandes ni subtareas).
    if (tarea.estado === 'por hacer' && !tarea.asignado_a && !puedeTomarTarea(user.rol, tarea, tareasAll)) {
      showToast('Solo puedes tomar tareas individuales', 'danger');
      return;
    }

    // "Por hacer" también es el mismo estado real que "Sin asignar" — soltar aquí desde
    // "Sin asignar" mueve la tarjeta a "Por hacer" de inmediato (se anima el acomodo) y
    // bloquea la interfaz; recién al terminar la animación aparece el modal de
    // confirmación, el mismo que usa el botón "Tomar tarea". Si se cancela, como el dato
    // real nunca cambió, la tarjeta vuelve sola a "Sin asignar".
    if (toCol === 'por hacer' && tarea.estado === 'por hacer' && !tarea.asignado_a) {
      // Solo una tarjeta "en vuelo" a la vez: si otra ya espera su confirmación,
      // sobrescribir tomarId haría que esa primera regresara sola a "Sin asignar".
      if (tomarId) return;
      setTomarId(id);
      setBloqueado(true);
      setTimeout(() => {
        setBloqueado(false);
        setMostrarTomarModal(true);
      }, 200);
      return;
    }

    const to = toCol;
    if (tarea.estado === to) return;

    // Desde "Sin asignar" lo normal es pasar solo a "Por hacer" (ya tratado arriba). Forzarla a
    // otra columna pide confirmar el salto; al confirmarlo sigue el flujo normal (avanzarA).
    if (tarea.estado === 'por hacer' && !tarea.asignado_a) {
      if (to === 'terminada' && !esLiderOAdmin(user.rol)) {
        showToast('No puedes unir directo a dev — manda la tarea a revisión', 'danger');
        return;
      }
      setSalto({ id, to });
      return;
    }

    avanzarA(id, to);
  }

  // Flujo al soltar en una columna real. Lee la tarea del store y no del render porque, tras
  // confirmar un salto desde "Sin asignar", se acaba de tomar en ese mismo click.
  function avanzarA(id: string, to: EstadoTarea) {
    const tarea = useStore.getState().tareas.find((t) => t.id === id);
    if (!tarea) return;

    // En producción -> Por hacer con progreso: se permite, pero borra lo hecho (escribir "eliminar").
    if (to === 'por hacer' && tarea.estado === 'en producción') {
      const st = useStore.getState();
      if (progresoDe(st.tareas, st.commits, id).length > 0) {
        setBorrarProgresoId(id);
        return;
      }
    }
    // Reabrir (terminada -> en revisión): candado "reabrir" con motivo, y tope de reaperturas.
    if (tarea.estado === 'terminada' && to === 'en revisión') {
      if (!puedeReabrir(tarea, user.rol)) {
        showToast(
          `Esta tarea ya se reabrió ${LIMITE_REAPERTURAS} veces — solo el Administrador puede reabrirla otra vez`,
          'danger'
        );
        return;
      }
      setReabrirId(id);
      return;
    }

    // Desarrollador/Tester no pueden mandar a "terminada" directo — solo vía revisión
    if (to === 'terminada' && !esLiderOAdmin(user.rol)) {
      showToast('No puedes unir directo a dev — manda la tarea a revisión', 'danger');
      return;
    }

    // Líder/Administrador: mergear a dev pide el mismo candado "autorizar" que la pantalla Revisión.
    if (to === 'terminada') {
      if (puedeAvanzar(id, to)) setPendingMove({ id, to });
      return;
    }

    // Mandar a revisión: doble candado ("mandar a revisar") para Desarrollador/Tester
    if (to === 'en revisión' && !esLiderOAdmin(user.rol)) {
      if (tarea.pendiente_aprobacion) {
        showToast('Esta tarea está pendiente de aprobación — no se puede mandar a revisión', 'danger');
        return;
      }
      if (puedeAvanzar(id, to)) setPendingMove({ id, to });
      return;
    }

    moverTarea(id, to);
  }

  const activeTask = activeId ? tareasAll.find((t) => t.id === activeId) : null;
  const esDueno = (t: Tarea) => t.asignado_a === user.email;
  const puedeAutorizarPropia = user.rol === 'Administrador' || user.rol === 'Líder';

  function renderCard(t: Tarea) {
    const nHijos = childrenCount(t.id);
    // Viendo un backlog: las tareas que ya trabaja un sprint van en gris, con el sprint donde están.
    const ocupadaPor =
      sprintActual && !sprintActual.con_fecha && t.sprint_id ? sprints.find((sp) => sp.id === t.sprint_id)?.nombre : undefined;
    const footer = (
      <div className="flex flex-wrap items-center gap-1.5">
        {ocupadaPor && (
          <span className="chip w-full justify-center border border-border bg-surface-3 text-muted">en {ocupadaPor}</span>
        )}
        <button className="btn-ghost btn-sm" onClick={() => setDetalle(t)}>
          Ver detalle
        </button>
        {/* Tomar tarea (crea rama) */}
        {!t.asignado_a && t.estado === 'por hacer' && puedeTomarTarea(user.rol, t, tareasAll) && (
          <button
            className="btn-outline btn-sm"
            onClick={() => { setTomarId(t.id); setMostrarTomarModal(true); }}
          >
            <Icono nombre="mano" className="h-3.5 w-3.5" sinColor /> Tomar tarea
          </button>
        )}
        {/* Líder/Admin: autorizar su propia tarea directamente */}
        {t.estado === 'en producción' && esDueno(t) && puedeAutorizarPropia && !esTareaRoja(t) && (
          <button
            className="btn-primary btn-sm"
            onClick={() => puedeAvanzar(t.id, 'terminada') && setPendingMove({ id: t.id, to: 'terminada' })}
          >
            <Icono nombre="check" className="h-3.5 w-3.5" sinColor /> Terminar (unir a dev)
          </button>
        )}
      </div>
    );
    return (
      <DraggableCard
        key={t.id}
        tarea={t}
        childCount={nHijos}
        onOpenFolder={() => setFocusId(t.id)}
        onOpenDetalle={nHijos === 0 ? () => setDetalle(t) : undefined}
        tipoResumen={nHijos > 0 ? tipoResumenDe(t.id).resumen : undefined}
        onOpenTipo={(tipo) => abrirTipoEspecifico(t.id, tipo)}
        estadoResumen={nHijos > 0 ? estadoResumenDe(t.id) : undefined}
        footer={footer}
        ocultarResponsable={t.estado === 'por hacer'}
        disabled={!!tomarId}
        resaltada={resaltada === t.id}
        atenuada={!!ocupadaPor}
      />
    );
  }

  function renderTablero(items: Tarea[], grupoKey: string, modoForzadoAqui: 'general' | 'especifica') {
    return (
      <div className="flex gap-4 overflow-x-auto pb-2">
        {COLUMNAS.filter((col) => seVe(col.id)).map((col) => {
          const colItems = porColumnaVisualDe(items, col.id);
          return (
            <Column
              key={`${grupoKey}-${col.id}`}
              col={col}
              count={colItems.length}
              droppableId={`${grupoKey}:${col.id}`}
            >
              {col.id === 'sin-asignar' && (
                <button
                  type="button"
                  onClick={() => {
                    setModoForzadoCrear(modoForzadoAqui);
                    setShowCrear(true);
                  }}
                  className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-dashed border-border-strong/50 bg-surface-2/40 py-2.5 text-sm font-medium text-muted transition hover:border-primary hover:text-primary"
                >
                  + Nueva tarea
                </button>
              )}
              {colItems.map((t) => renderCard(t))}
              {colItems.length === 0 && col.id !== 'sin-asignar' && (
                <div className="grid h-24 place-items-center rounded-lg border border-dashed border-border/60 text-xs text-faint">
                  {unaColumna ? 'No hay tareas aquí' : 'Suelta tarjetas aquí'}
                </div>
              )}
            </Column>
          );
        })}
      </div>
    );
  }

  return (
    <div>
      {bloqueado && <div className="fixed inset-0 z-[60] cursor-wait" />}
      {tareaEnFoco ? (
        <PageHeader
          title={tareaEnFoco.titulo}
          desc={`${tareaEnFoco.id} · viendo sus subtareas`}
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                {tipoResumenDe(tareaEnFoco.id).resumen.map(({ tipo, count }) => {
                  const m = tipoMeta[tipo];
                  return (
                    <button
                      key={tipo}
                      onClick={() => abrirTipoEspecifico(tareaEnFoco.id, tipo)}
                      className="chip border transition hover:brightness-125"
                      style={{ color: m.color, borderColor: conAlfa(m.color, '55'), background: conAlfa(m.color, '18') }}
                      title={`Ir a la subtarea de ${tipo}`}
                    >
                      <Icono nombre={m.icono} className="h-3.5 w-3.5" sinColor />
                      {count > 1 && <span className="font-semibold">{count}</span>}
                    </button>
                  );
                })}
              </div>
              <EstadoBadge estado={tareaEnFoco.estado} />
              {tareaEnFoco.asignado_a && <Avatar email={tareaEnFoco.asignado_a} size={22} />}
              <button
                className="btn-outline btn-sm"
                onClick={() => setFocusId(esRaiz(tareaEnFoco) ? null : tareaEnFoco.tarea_padre_id)}
              >
                {esRaiz(tareaEnFoco) ? '← Todas las tareas' : '← Tarea padre'}
              </button>
            </div>
          }
        />
      ) : (
        <PageHeader
          title="Tablero Scrum"
          desc={
            sprintActual
              ? `Viendo solo las tareas de ${sprintActual.nombre}${sprintActual.con_fecha ? ` (${sprintActual.fecha_inicio} → ${sprintActual.fecha_fin})` : ''}.`
              : 'Arrastra las tarjetas para cambiar su estado.'
          }
          actions={
            <span className="chip border border-border bg-surface-2 text-muted">
              {visibles.filter(esRaiz).length} tareas principales
            </span>
          }
        />
      )}

      <div className="card p-3 sm:p-5">
        {/* Breadcrumb navegación tipo carpeta + interruptores de columnas visibles */}
        <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-sm">
            {/* Siempre con fondo, para que se lea como botón; al pasar el mouse se aclara más. */}
            <button
              onClick={() => setFocusId(null)}
              className={`rounded-md border border-border bg-surface-3 px-2 py-1 transition hover:border-border-strong hover:bg-border-strong hover:text-text ${
                !focusId ? 'font-semibold text-text' : 'text-muted'
              }`}
            >
              <span className="inline-flex items-center gap-1.5"><Icono nombre="scrum" className="h-3.5 w-3.5" /> Tareas</span>
            </button>
            <div className="flex items-center gap-0.5 rounded-lg border border-border bg-surface-2 p-0.5">
              <button
                onClick={() => setSoloMias(false)}
                className={`whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium transition ${
                  !soloMias ? 'bg-surface-3 text-text' : 'text-faint hover:text-muted'
                }`}
              >
                Todas las tareas
              </button>
              <button
                onClick={() => setSoloMias(true)}
                className={`whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium transition ${
                  soloMias ? 'bg-surface-3 text-text' : 'text-faint hover:text-muted'
                }`}
              >
                Mis tareas
              </button>
            </div>
            {/* Sprints y backlogs: elegir uno deja en el tablero solo sus tareas. */}
            <select
              className={`max-w-full rounded-lg border bg-surface-2 px-2.5 py-1 text-xs font-medium outline-none transition ${
                sprintActual ? 'border-primary/50 text-text' : 'border-border text-muted'
              }`}
              value={sprintActual ? sprintActual.id : ''}
              onChange={(e) => {
                params.delete('dentro');
                if (e.target.value) params.set('sprint', e.target.value);
                else params.delete('sprint');
                setParams(params);
              }}
              title="Ver solo las tareas de un sprint o backlog"
            >
              <option value="">Todos los sprints y backlogs</option>
              {sprints.some((sp) => sp.con_fecha) && (
                <optgroup label="Sprints">
                  {sprints
                    .filter((sp) => sp.con_fecha)
                    .map((sp) => (
                      <option key={sp.id} value={sp.id}>
                        {sp.nombre}
                        {sp.cerrado ? ' (cerrado)' : ''}
                      </option>
                    ))}
                </optgroup>
              )}
              {sprints.some((sp) => !sp.con_fecha) && (
                <optgroup label="Backlogs">
                  {sprints
                    .filter((sp) => !sp.con_fecha)
                    .map((sp) => (
                      <option key={sp.id} value={sp.id}>
                        {sp.nombre}
                      </option>
                    ))}
                </optgroup>
              )}
            </select>
            <div className="relative w-56 min-w-0 max-w-full">
              <input
                type="search"
                aria-label="Buscar tareas"
                placeholder="Buscar tareas"
                value={busqueda}
                onChange={(e) => setBusqueda(e.target.value)}
                className="w-full rounded-lg border border-border bg-surface-2 py-1 pl-3 pr-8 text-xs text-text outline-none placeholder:text-faint focus:border-primary/60"
              />
              <Icono nombre="buscar" className="pointer-events-none absolute right-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-faint" />
            </div>
            {breadcrumb.map((c) => (
              <span key={c.id} className="flex items-center gap-1.5">
                <span className="text-faint">/</span>
                <button
                  onClick={() => setFocusId(c.id)}
                  className="rounded-md px-2 py-1 text-muted transition hover:bg-surface-3 hover:text-text"
                >
                  {c.titulo}
                </button>
              </span>
            ))}
          </div>
          <div className="hidden flex-wrap items-center gap-1.5 sm:flex">
            {COLUMNAS.map((col) => {
              const activa = !ocultas.has(col.id);
              return (
                <button
                  key={col.id}
                  onClick={() => toggleColumna(col.id)}
                  title={activa ? `Ocultar "${col.label}"` : `Mostrar "${col.label}"`}
                  className={`chip border transition ${
                    activa
                      ? 'border-border bg-surface-2 text-text'
                      : 'border-border/40 bg-transparent text-faint opacity-60'
                  }`}
                >
                  <svg
                    width="13"
                    height="13"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    style={{ color: activa ? col.dot : 'var(--t-apagado)' }}
                  >
                    <path d="M1 12s4-7 11-7 11 7 11 7-4 7-11 7-11-7-11-7z" />
                    {activa ? <circle cx="12" cy="12" r="3" /> : <line x1="2" y1="2" x2="22" y2="22" />}
                  </svg>
                  {col.label}
                </button>
              );
            })}
          </div>
        </div>

        <DndContext
          sensors={sensors}
          collisionDetection={unaColumna ? alSoltarEnPestana : undefined}
          autoScroll={!unaColumna}
          onDragStart={onDragStart}
          onDragEnd={onDragEnd}
        >
          {unaColumna && (
            <PestanasEstado columnas={COLUMNAS} elegida={pestana} cuantas={(id) => porColumnaVisualDe(nivelFiltrado, id).length} onElegir={setPestana} />
          )}
          {focusId ? (
            renderTablero(nivelFiltrado, 'focus', 'especifica')
          ) : (
            <div className="space-y-6">
              <div className="rounded-2xl border border-border border-l-4 border-l-primary bg-surface-2 p-2 sm:p-4">
                <h3 className="mb-3 flex items-center gap-2 text-base font-semibold text-text">
                  <Icono nombre="caja" className="h-4 w-4" /> Tareas generales
                  <span className="rounded-full bg-primary-soft px-2 py-0.5 text-xs font-normal text-indigo-200">
                    {generales.length}
                  </span>
                </h3>
                {renderTablero(generales, 'generales', 'general')}
              </div>
              <div className="rounded-2xl border border-border border-l-4 border-l-accent bg-surface-2 p-2 sm:p-4">
                <h3 className="mb-3 flex items-center gap-2 text-base font-semibold text-text">
                  <Icono nombre="usuario" className="h-4 w-4" /> Tareas individuales
                  <span className="rounded-full bg-accent-soft px-2 py-0.5 text-xs font-normal text-teal-200">
                    {individuales.length}
                  </span>
                </h3>
                {renderTablero(individuales, 'individuales', 'especifica')}
              </div>
            </div>
          )}

          <DragOverlay>
            {activeTask ? (
              <div className={unaColumna ? 'w-[220px] opacity-80' : 'w-[300px] rotate-2'}>
                <TaskCard
                  tarea={activeTask}
                  childCount={childrenCount(activeTask.id)}
                  tipoResumen={
                    childrenCount(activeTask.id) > 0 ? tipoResumenDe(activeTask.id).resumen : undefined
                  }
                  estadoResumen={childrenCount(activeTask.id) > 0 ? estadoResumenDe(activeTask.id) : undefined}
                />
              </div>
            ) : null}
          </DragOverlay>
        </DndContext>
      </div>

      {/* Terminar: mismo aviso de logs en los tableros. */}
      {pendingMove?.to === 'terminada' && tareasAll.find((t) => t.id === pendingMove.id) && (
        <TerminarRevisionModal
          key={pendingMove.id}
          tarea={tareasAll.find((t) => t.id === pendingMove.id)!}
          onClose={() => setPendingMove(null)}
          onConfirm={async () => { await autorizarMerge(pendingMove.id); setPendingMove(null); }}
        />
      )}
      <ConfirmLock
        open={!!pendingMove && pendingMove.to !== 'terminada'}
        onClose={() => setPendingMove(null)}
        onConfirm={() => {
          if (!pendingMove || pendingMove.to === 'terminada') return;
          moverTarea(pendingMove.id, pendingMove.to);
          setPendingMove(null);
        }}
        title="Mandar a revisión"
        tone="primary"
        palabra="mandar a revisar"
        confirmLabel="Mandar a revisar"
        description='La tarea pasará a "en revisión" y aparecerá en Revisión, visible para todo el equipo. Autorizan Líder/Administrador.'
      />

      {/* Salto de estados: se confirma y luego sigue el flujo normal de la columna destino */}
      <ConfirmarSaltoModal
        tarea={salto ? tareasAll.find((t) => t.id === salto.id) ?? null : null}
        to={salto?.to ?? null}
        onClose={() => setSalto(null)}
        onConfirm={async () => {
          if (!salto) return;
          const t = tareasAll.find((x) => x.id === salto.id);
          setSalto(null);
          if (t && t.estado === 'por hacer' && !t.asignado_a && !(await tomarTarea(salto.id, user.email))) return;
          avanzarA(salto.id, salto.to);
        }}
      />

      {/* Reabrir una tarea terminada (ya mergeada a dev): candado + motivo obligatorio */}
      <ConfirmLock
        open={!!reabrirId}
        onClose={() => setReabrirId(null)}
        onConfirm={(motivo) => {
          if (reabrirId) reabrirTarea(reabrirId, motivo ?? '');
          setReabrirId(null);
        }}
        title="Reabrir tarea terminada"
        palabra="reabrir"
        confirmLabel="Reabrir"
        requiereJustificacion
        justificacionLabel="Motivo de la reapertura"
        description={
          <>
            La tarea ya se unió a dev y volverá a "en revisión". Se avisará a Líderes y Administradores.{' '}
            <span className="font-semibold text-text">
              Reaperturas: {tareasAll.find((t) => t.id === reabrirId)?.reaperturas ?? 0}/{LIMITE_REAPERTURAS}
            </span>
            {' '}— al llegar al tope, solo el Administrador puede reabrirla.
          </>
        }
      />

      <BorrarProgresoModal tareaId={borrarProgresoId} onClose={() => setBorrarProgresoId(null)} />

      {/* Tomar tarea: crea su rama (toda tarea se trabaja en su propia rama) */}
      <ConfirmLock
        open={mostrarTomarModal}
        onClose={() => { setMostrarTomarModal(false); setTomarId(null); }}
        onConfirm={() => {
          if (tomarId) {
            void tomarTarea(tomarId, user.email).then((ok) => {
              if (ok) showToast('Rama creada y tu carpeta ya está en ella — ¡listo para trabajar!');
            });
          }
          setMostrarTomarModal(false);
          setTomarId(null);
        }}
        title="Tomar tarea"
        tone="primary"
        palabra="asignar"
        confirmLabel="Tomar y crear rama"
        description={'Al tomar la tarea se crea su rama y tu carpeta del proyecto pasa a ella. Podrás abrirla en Unity desde la pantalla de éxito.'}
      />

      {/* Nueva tarea — en la raíz crea una tarea raíz; dentro de una carpeta, una subtarea de ella */}
      {showCrear && (
        <CrearTareaModal
          onClose={() => setShowCrear(false)}
          onCreate={(data) => {
            crearTareaConSubtareas({ ...data, tarea_padre_id: focusId });
            setShowCrear(false);
          }}
          rolUsuario={user.rol}
          sprints={sprints}
          modoForzado={modoForzadoCrear}
          sprintInicial={sprintActual?.id}
        />
      )}

      {/* Detalle de tarea */}
      <DetalleTareaModal tarea={detalle} onClose={() => setDetalle(null)} />
    </div>
  );
}
