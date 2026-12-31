import { useEffect, useRef, useState } from 'react';
import { NavLink, useLocation } from 'react-router-dom';
import { Modal } from './Modal';
import { SelectorCarpeta } from './SelectorCarpeta';
import { useStore } from '../store/useStore';
import { conversacionesSinLeer, useAhoraSilencios } from '../lib/chat';
import { api, enTauri, mensajeDeError, nombreDeRepo, proyectosPadreUnity, unoPorRepo } from '../lib/api';
import type { Rol, WorkspaceUnityVC } from '../types';
import * as fx from '../data/fixtures';
import { Icono } from './Icono';
import { useVentanasProyecto } from './SinProyecto';
import { useProyectosDelServidor } from './ProyectosDelServidor';
import { useSolicitudes, type EntradaSolicitar } from '../store/useSolicitudes';
import { idProyecto, leerOcultos, ocultarProyecto } from '../lib/proyectosOcultos';
import { leerUltimoProyecto } from '../lib/ultimoProyecto';
import logoB from '../assets/logo-b.png';

interface NavItem {
  to: string;
  icon: string;
  label: string;
}


// Secciones del menú (el orden es el de siempre). Papelera y Ajustes van abajo, aparte.
const SECCIONES: { titulo: string | null; items: NavItem[] }[] = [
  {
    titulo: 'Trabajo',
    items: [
      { to: '/scrum', icon: 'scrum', label: 'Tareas (Scrum)' },
      { to: '/lista', icon: 'lista', label: 'Lista de tareas' },
      { to: '/planificacion', icon: 'planificacion', label: 'Planificación' },
      { to: '/categorias', icon: 'categorias', label: 'Categorías' },
      { to: '/revision', icon: 'revision', label: 'Revisión' },
    ],
  },
  {
    titulo: 'Seguimiento',
    items: [
      { to: '/resumen', icon: 'resumen', label: 'Resumen' },
      { to: '/avance', icon: 'avance', label: 'Avance' },
      { to: '/pendientes', icon: 'pendientes', label: 'Pendientes' },
      { to: '/reportes', icon: 'reportes', label: 'Reportes' },
      { to: '/branches', icon: 'branches', label: 'Ramas' },
    ],
  },
  { titulo: 'Equipo', items: [{ to: '/usuarios', icon: 'usuarios', label: 'Usuarios' }] },
];
const ABAJO: NavItem[] = [
  { to: '/papelera', icon: 'papelera', label: 'Papelera' },
  { to: '/ajustes', icon: 'ajustes', label: 'Ajustes' },
];

// Clases literales (no armadas con template) para que Tailwind las genere.
const PUNTO_ROJO = { solido: 'bg-red-500', halo: 'bg-red-500/25' };
const PUNTO_AZUL = { solido: 'bg-primary', halo: 'bg-primary/25' };
const PUNTO_AMARILLO = { solido: 'bg-yellow-400', halo: 'bg-yellow-400/25' };
const PUNTO_VERDE_OSCURO = { solido: 'bg-green-700', halo: 'bg-green-700/30' };
const PUNTO_BLANCO = { solido: 'bg-circulo', halo: 'bg-circulo/25' };

interface SidebarProps {
  colapsado: boolean;
  onToggle: () => void;
  /** Pantalla angosta: el menú es un cajón sobre el contenido, no una columna fija. */
  cajon?: boolean;
  /** Solo con `cajon`: si está a la vista. */
  abierto?: boolean;
}

export function Sidebar({ colapsado, onToggle, cajon = false, abierto = false }: SidebarProps) {
  const tareas = useStore((s) => s.tareas);
  const edicionesPendientes = useStore((s) => s.edicionesPendientes);
  const sprints = useStore((s) => s.sprints);

  const documentosPendientes = useStore((s) => s.documentos.filter((d) => d.pendiente).length);
  const totalPendientes =
    tareas.filter((t) => t.pendiente_aprobacion && !t.eliminada).length + edicionesPendientes.length + documentosPendientes;
  // Número del Chat: cuántas conversaciones tienen algo sin leer (no cuántos mensajes).
  const mensajes = useStore((s) => s.mensajes);
  const gruposChat = useStore((s) => s.gruposChat);
  const chatsEliminados = useStore((s) => s.chatsEliminados);
  const yoEmail = useStore((s) => s.currentEmail);
  const silenciados = useStore((s) => s.chatsSilenciados);
  const ahoraChat = useAhoraSilencios(silenciados);
  const chatSinLeer = conversacionesSinLeer({
    mensajes,
    grupos: gruposChat,
    eliminados: chatsEliminados,
    silenciados,
    yo: yoEmail,
    ahora: ahoraChat,
  });
  const totalPapelera = tareas.filter((t) => t.eliminada).length;
  const totalRevision = tareas.filter((t) => t.estado === 'en revisión' && !t.eliminada).length;

  // Puntos de aviso: cada panel tiene una "huella" de sus datos. El punto se enciende si cambió desde la
  // última vez que entraste a ese panel, y se apaga al entrar (y mientras estás ahí).
  const usuarios = useStore((s) => s.usuarios);
  const documentos = useStore((s) => s.documentos);
  const vistos = useStore((s) => s.vistos);
  const marcarVisto = useStore((s) => s.marcarVisto);
  const vistosCargados = useStore((s) => s.vistosCargados);
  const cargarVistos = useStore((s) => s.cargarVistos);
  const cargarConfiguracionProyecto = useStore((s) => s.cargarConfiguracionProyecto);
  const revisionEquipo = useStore((s) => s.revisionEquipo);
  const versionDatos = useStore((s) => s.versionDatos);
  const proyectoAbierto = useStore((s) => !!s.proyectoActual);
  const cargarSprints = useStore((s) => s.cargarSprints);
  const cargarDocumentos = useStore((s) => s.cargarDocumentos);
  useEffect(() => {
    void cargarVistos();
  }, [revisionEquipo, cargarVistos]);
  // El nombre y la imagen los puede cambiar un Administrador desde otro equipo.
  useEffect(() => {
    void cargarConfiguracionProyecto();
    // Los puntos y el número de Pendientes también salen de estos dos, aunque no se abra su pantalla.
    if (!enTauri() || !proyectoAbierto) return;
    void cargarSprints();
    void cargarDocumentos();
  }, [revisionEquipo, versionDatos, proyectoAbierto, cargarConfiguracionProyecto, cargarSprints, cargarDocumentos]);
  const location = useLocation();
  const vivas = tareas.filter((t) => !t.eliminada);
  const huellaTareas = vivas
    .map((t) => `${t.id}:${t.estado}:${t.asignado_a ?? ''}:${t.titulo}:${t.pendiente_aprobacion ? 1 : 0}`)
    .join('|');
  const huellas: Record<string, string> = {
    '/proyecto': documentos.map((d) => `${d.id}:${d.pendiente ? 1 : 0}`).join('|'),
    '/scrum': huellaTareas,
    '/lista': huellaTareas,
    '/categorias': huellaTareas,
    '/resumen': huellaTareas,
    '/avance': huellaTareas,
    '/planificacion': sprints.map((s) => `${s.id}:${s.cerrado ? 1 : 0}`).join('|'),
    '/reportes': sprints.filter((s) => s.con_fecha).map((s) => `${s.id}:${s.cerrado ? 1 : 0}`).join('|'),
    '/branches': vivas.filter((t) => t.rama_asociada).map((t) => `${t.id}:${t.estado}`).join('|'),
    '/usuarios': usuarios.map((u) => `${u.email}:${u.rol}`).join('|'),
  };
  const rutaActual = Object.keys(huellas).find((r) => location.pathname === r || location.pathname.startsWith(`${r}/`));
  const huellaActual = rutaActual ? huellas[rutaActual] : undefined;
  useEffect(() => {
    if (vistosCargados && rutaActual && huellaActual !== undefined) marcarVisto(rutaActual, huellaActual);
  }, [vistosCargados, rutaActual, huellaActual, marcarVisto]);
  const hayNovedad = (ruta: string) => vistosCargados && !!huellas[ruta] && huellas[ruta] !== vistos[ruta];

  const solicitudes = useSolicitudes((s) => s.lista.length);
  const badgeByPath: Record<string, number> = {
    '/pendientes': totalPendientes,
    '/papelera': totalPapelera,
    '/revision': totalRevision,
    ...(solicitudes > 0 ? { '/usuarios': solicitudes } : {}),
    ...(chatSinLeer > 0 ? { '/chat': chatSinLeer } : {}),
  };

  const colorBadgePorRuta: Record<string, string> = {
    '/pendientes': 'bg-amber-500/20 text-amber-300',
    '/papelera': 'bg-red-500/20 text-red-300',
    '/revision': 'bg-fuchsia-500/20 text-fuchsia-300',
    '/chat': 'bg-green-500/20 text-green-300',
  };

  // Color del punto de cada panel (solo se muestra si hay algo nuevo, ver huellas arriba).
  const COLOR_PUNTO: Record<string, { solido: string; halo: string }> = {
    '/proyecto': PUNTO_BLANCO,
    '/scrum': PUNTO_AMARILLO,
    '/lista': PUNTO_AZUL,
    '/categorias': PUNTO_AZUL,
    '/resumen': PUNTO_AZUL,
    '/avance': PUNTO_AZUL,
    '/planificacion': PUNTO_BLANCO,
    '/reportes': PUNTO_ROJO,
    '/branches': PUNTO_VERDE_OSCURO,
    '/usuarios': PUNTO_AZUL,
  };
  const puntoDeRuta = (to: string) => (hayNovedad(to) ? COLOR_PUNTO[to] ?? PUNTO_AZUL : null);

  const etiquetaToggle = colapsado ? 'Expandir menú' : 'Contraer menú';
  // Botoncito para contraer/expandir: redondo, pegado al borde derecho del menú y a media altura.
  const botonToggle = (
    <button
      type="button"
      onClick={onToggle}
      title={etiquetaToggle}
      aria-label={etiquetaToggle}
      aria-expanded={!colapsado}
      className="absolute right-0 top-1/2 z-40 grid h-12 w-5 -translate-y-1/2 translate-x-1/2 place-items-center rounded-md border border-border-strong bg-surface-3 text-text/80 shadow-pop transition hover:bg-border hover:text-text"
    >
      <svg
        viewBox="0 0 20 20"
        className={`h-3.5 w-3.5 transition-transform ${colapsado ? 'rotate-180' : ''}`}
        fill="none"
        stroke="currentColor"
        strokeWidth="2.4"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M12.5 5l-5 5 5 5" />
      </svg>
    </button>
  );

  // Menú del proyecto (click en BranchBoard): se cierra al hacer click fuera.
  const cambiarDeProyecto = useStore((s) => s.cambiarDeProyecto);
  const cerrarProyecto = useStore((s) => s.cerrarProyecto);
  const setAbriendoProyecto = useStore((s) => s.setAbriendoProyecto);
  const entrarAProyecto = useStore((s) => s.entrarAProyecto);
  const cerrarSesion = useStore((s) => s.cerrarSesionBranchBoard);
  const reconectarUnityVc = useStore((s) => s.reconectarUnityVc);
  const cmSesionActiva = useStore((s) => s.cmSesionActiva);
  const abrirVentana = useVentanasProyecto((s) => s.abrir);
  const workspaces = useStore((s) => s.workspaces);
  const proyectosServidor = useStore((s) => s.proyectosServidor);
  const cargarWorkspacesYProyectos = useStore((s) => s.cargarWorkspacesYProyectos);
  const setEmail = useStore((s) => s.setEmail);
  const [confirmarCerrarSesion, setConfirmarCerrarSesion] = useState(false);
  // "Nuevo proyecto": traer uno local de Unity VC que aún no usa BranchBoard, o crear uno nuevo.
  const [nuevoProyecto, setNuevoProyecto] = useState(false);
  // "Cargar proyecto" es una ventana compartida (SinProyecto.tsx): Unity VC, carpeta o archivo .bbproyecto.
  const proyectosUnity = proyectosPadreUnity(proyectosServidor);
  const sinBranchBoard = unoPorRepo(workspaces.filter((w) => !w.tiene_db_branchboard));
  const setWorkspaces = useStore((s) => s.setWorkspaces);
  const setRolActual = useStore((s) => s.setRolActual);
  const normalizada = (p: string) => p.replace(/\//g, '\\').toLowerCase();
  const [proyectoUnityNuevo, setProyectoUnityNuevo] = useState('');
  const [nombreNuevo, setNombreNuevo] = useState('');
  const [carpetaNueva, setCarpetaNueva] = useState(() => (enTauri() ? '' : 'D:\\Unity'));
  const [ocupadoNuevo, setOcupadoNuevo] = useState<'creando' | string | null>(null);
  const [errorNuevoProyecto, setErrorNuevoProyecto] = useState<string | null>(null);
  const proyectoUnityEfectivo = proyectoUnityNuevo || proyectosUnity[0] || '';
  // Configurar en BranchBoard un proyecto de Unity VC que aún no lo usa en este equipo: crea sus datos y una
  // llave de Administrador nueva, así que se confirma antes (un clic suelto en la lista no debe hacerlo).
  const [porTraer, setPorTraer] = useState<WorkspaceUnityVC | null>(null);
  // Recién clonado desde "Cargar proyecto": se configura y se entra sin preguntar (clonar ya fue la decisión).
  const trasClonar = useVentanasProyecto((s) => s.trasClonar);
  useEffect(() => {
    if (!trasClonar) return;
    const ws = trasClonar;
    useVentanasProyecto.getState().setTrasClonar(null);
    setErrorNuevoProyecto(null);
    // Sin abrir "Nuevo proyecto": el área central muestra "Abriendo…"; la ventana sale solo si falla.
    // Si ya tiene sus datos de BranchBoard no hay nada que configurar: se abre como en "Tus proyectos".
    if (ws.tiene_db_branchboard) void abrirWorkspace(ws);
    else void traer(ws);
    // traer() se recrea en cada render; solo importa el aviso de clonado.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [trasClonar]);
  const traer = async (ws: WorkspaceUnityVC) => {
    if (!enTauri()) {
      cerrarNuevo();
      cambiarDeProyecto();
      return;
    }
    setOcupadoNuevo(ws.ruta);
    setErrorNuevoProyecto(null);
    const fallo = (mensaje: string) => {
      setErrorNuevoProyecto(mensaje);
      setNuevoProyecto(true);
    };
    setAbriendoProyecto(nombreDeRepo(ws));
    let abrirAparte = false;
    try {
      const res = await api.traerProyecto(ws.ruta);
      if (res.entrada.estado === 'solicitar_acceso') {
        setNuevoProyecto(false);
        await ofrecerSolicitud(res.entrada);
        return;
      }
      if (res.entrada.estado !== 'dentro') {
        const mensajes: Record<Exclude<typeof res.entrada.estado, 'dentro' | 'solicitar_acceso'>, string> = {
          esperar_dueno:
            'Este proyecto no usa BranchBoard todavía. Solo el dueño del repositorio en Unity VC puede traerlo primero para quedar como Administrador.',
          no_registrado:
            'Este proyecto ya existe en el equipo, pero tu cuenta todavía no está registrada en él.',
          pendiente:
            'Tu cuenta está pendiente de confirmación por el Administrador en este proyecto.',
        };
        fallo(mensajes[res.entrada.estado]);
        return;
      }
      setWorkspaces([
        ...workspaces.filter((w) => normalizada(w.ruta) !== normalizada(res.workspace.ruta)),
        res.workspace,
      ]);
      // Sin carpeta compartida (#244): se entra directo.
      setEmail(res.entrada.email);
      setRolActual(res.entrada.rol);
      entrarAProyecto(res.entrada.proyecto, res.workspace.nombre, undefined, { tipo: 'unity', ruta: res.workspace.ruta });
      showToast(`Proyecto ${res.workspace.nombre} configurado — eres su ${res.entrada.rol}`);
      setNuevoProyecto(false);
      setNombreNuevo('');
    } catch (e) {
      // La lista de workspaces pudo estar desactualizada: si ya estaba configurado, se abre y listo.
      if (mensajeDeError(e).includes('ya está configurado con BranchBoard')) {
        abrirAparte = true;
        return;
      }
      fallo(mensajeDeError(e));
    } finally {
      setOcupadoNuevo(null);
      setAbriendoProyecto(null);
      if (abrirAparte) {
        setNuevoProyecto(false);
        void abrirWorkspace(ws);
      }
    }
  };
  const cerrarNuevo = () => {
    if (ocupadoNuevo) return;
    setNuevoProyecto(false);
    setProyectoUnityNuevo('');
    setNombreNuevo('');
    setErrorNuevoProyecto(null);
  };
  const proyectoActual = useStore((s) => s.proyectoActual);
  const workspaceActual = useStore((s) => s.workspaceActual);
  const showToast = useStore((s) => s.showToast);
  const [menuProyecto, setMenuProyecto] = useState(false);
  // Proyectos sin Unity VC de la cuenta en el servidor (#240): también son "Tus proyectos".
  const delServidor = useProyectosDelServidor(menuProyecto);
  const [confirmarSalir, setConfirmarSalir] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  // "⋮" de cada fila de "Tus proyectos": una abierta a la vez; se cierra junto con el menú.
  const correoCuenta = useStore((s) => s.cuentaBranchBoard?.correo ?? s.currentEmail);
  const [ocultos, setOcultos] = useState<string[]>(() => leerOcultos(correoCuenta));
  useEffect(() => setOcultos(leerOcultos(correoCuenta)), [correoCuenta, menuProyecto]);
  // Por id: el nombre puede cambiar con el proyecto abierto (la lista del servidor conserva el original).
  const destinoAbierto = proyectoActual ? leerUltimoProyecto(correoCuenta) : null;
  const esElAbierto = (p: { id: string; nombre: string }) =>
    destinoAbierto?.tipo === 'servidor' ? destinoAbierto.id === p.id : !destinoAbierto && p.nombre === proyectoActual;
  const [opcionesDe, setOpcionesDe] = useState<string | null>(null);
  useEffect(() => {
    if (!menuProyecto) setOpcionesDe(null);
  }, [menuProyecto]);
  // Al intentar abrir otro proyecto, el backend ya cerró el que estaba abierto: la pantalla lo refleja.
  const ofrecerSolicitud = async (entrada: EntradaSolicitar) => {
    if (useStore.getState().proyectoActual) await cerrarProyecto();
    useSolicitudes.getState().setPedir(entrada);
  };
  const abrirWorkspace = async (ws: WorkspaceUnityVC) => {
    setMenuProyecto(false);
    if (!enTauri()) {
      entrarAProyecto(ws.nombre);
      showToast(`Cambiaste al proyecto ${ws.nombre}`);
      return;
    }
    setAbriendoProyecto(nombreDeRepo(ws));
    try {
      const res = await api.entrarAProyecto(ws.ruta, () => ({
        estado: 'dentro',
        email: yoEmail,
        rol: 'Administrador',
        rol_verificado: true,
        proyecto: ws.nombre,
        configurado_ahora: false,
      }));
      if (res.estado === 'solicitar_acceso') {
        await ofrecerSolicitud(res);
        return;
      }
      if (res.estado !== 'dentro') {
        cambiarDeProyecto();
        showToast(`Revisa el acceso para ${ws.nombre}`, 'info');
        return;
      }
      setEmail(res.email);
      setRolActual(res.rol);
      entrarAProyecto(res.proyecto, ws.nombre, undefined, res.destino);
      showToast(`Cambiaste al proyecto ${res.proyecto}`);
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setAbriendoProyecto(null);
    }
  };
  const abrirDelServidor = async (p: { id: string; nombre: string }) => {
    setMenuProyecto(false);
    setAbriendoProyecto(p.nombre);
    try {
      const res = await api.abrirProyectoServidor(p.id, () => {
        throw new Error('Solo en la app de escritorio');
      });
      if (res.estado !== 'dentro') {
        showToast(`Ya no estás en el equipo de ${p.nombre}`, 'info');
        return;
      }
      setEmail(res.email);
      setRolActual(res.rol);
      entrarAProyecto(res.proyecto, res.proyecto, '', res.destino);
      showToast(`Cambiaste al proyecto ${res.proyecto}`);
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setAbriendoProyecto(null);
    }
  };
  // "Cerrar proyecto" en el ⋮: lo quita de "Tus proyectos" (y, si es el abierto, sale de él). No borra
  // nada: sigue en "Cargar proyecto" y vuelve a la lista al abrirlo.
  const cerrarDeLaLista = async (clave: string, nombre: string, actual: boolean) => {
    if (actual) {
      setMenuProyecto(false);
      if (!(await cerrarProyecto())) return;
    }
    setOcultos(ocultarProyecto(correoCuenta, clave));
    setOpcionesDe(null);
    if (!actual) showToast(`Proyecto ${nombre} cerrado. Lo encuentras en "Cargar proyecto".`, 'info');
  };
  const opcion = 'flex w-full items-center gap-2 py-1.5 pl-6 pr-3 text-left text-[13px] text-text transition hover:bg-surface-3';
  const filaProyecto = (f: {
    clave: string;
    nombre: string;
    detalle: string;
    detalleMono?: boolean;
    actual: boolean;
    abrir: () => void;
  }) => (
    <div key={f.clave} className={f.actual ? 'bg-primary-soft' : ''}>
      <div className="flex items-center">
        <button
          type="button"
          disabled={f.actual}
          className={`flex min-w-0 flex-1 items-center gap-2 py-2 pl-3 text-left text-sm text-text transition ${
            f.actual ? 'cursor-default' : 'hover:bg-surface-3'
          }`}
          onClick={f.abrir}
        >
          <span className="min-w-0 flex-1">
            <span className="block truncate font-medium">{f.nombre}</span>
            <span className={`block truncate text-[10px] text-faint ${f.detalleMono ? 'font-mono' : ''}`}>{f.detalle}</span>
          </span>
          {f.actual && <span className="shrink-0 text-[10px] text-primary">actual</span>}
        </button>
        <button
          type="button"
          aria-label={`Opciones de ${f.nombre}`}
          aria-expanded={opcionesDe === f.clave}
          title="Opciones"
          className="mx-1 shrink-0 rounded-md px-2 py-1 text-base leading-none text-muted transition hover:bg-surface-3 hover:text-text"
          onClick={() => setOpcionesDe((v) => (v === f.clave ? null : f.clave))}
        >
          ⋮
        </button>
      </div>
      {opcionesDe === f.clave && (
        <div className="pb-1">
          {!f.actual && (
            <button type="button" className={opcion} onClick={f.abrir}>
              <Icono nombre="carpetaAbierta" className="h-3.5 w-3.5" /> Abrir proyecto
            </button>
          )}
          <button type="button" className={opcion} onClick={() => void cerrarDeLaLista(f.clave, f.nombre, f.actual)}>
            <Icono nombre="x" className="h-3.5 w-3.5" /> Cerrar proyecto
          </button>
        </div>
      )}
    </div>
  );
  useEffect(() => {
    if (!menuProyecto) return;
    const fuera = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuProyecto(false);
    };
    document.addEventListener('mousedown', fuera);
    return () => document.removeEventListener('mousedown', fuera);
  }, [menuProyecto]);
  const salir = async () => {
    setConfirmarSalir(false);
    // En la app de escritorio se pide cerrar la ventana a Tauri: pasa por el mismo control del backend
    // que la X (con una operación de Unity VC en curso no se cierra y se avisa). En el navegador, el
    // mockup solo puede cerrar la pestaña si la abrió un script; si no, avisa.
    if (enTauri()) {
      try {
        const { getCurrentWindow } = await import('@tauri-apps/api/window');
        await getCurrentWindow().close();
      } catch (e) {
        showToast(mensajeDeError(e), 'danger');
      }
      return;
    }
    window.close();
    showToast('En la app de escritorio, aquí se cierra BranchBoard', 'info');
  };

  const renderItem = (item: NavItem) => {
    const badge = badgeByPath[item.to];
    const punto = puntoDeRuta(item.to);

    return (
      <NavLink
        key={item.to}
        to={item.to}
        title={colapsado ? item.label + (badge ? ` (${badge})` : '') : undefined}
        aria-label={item.label}
        onClick={() => {
          if (!useStore.getState().proyectoActual && item.to !== '/ajustes') useVentanasProyecto.getState().llamarAtencion();
        }}
        className={({ isActive }) =>
          `nav-link ${isActive ? 'nav-link-active' : ''} ${colapsado ? 'relative justify-center px-0' : ''}`
        }
      >
        {/* El proyecto todavía no tiene ícono: círculo blanco. */}
        {item.to === '/proyecto' ? (
          <span className="grid h-[18px] w-[18px] shrink-0 place-items-center">
            <span className="h-3.5 w-3.5 rounded-full border border-circulo/80" />
          </span>
        ) : (
          <Icono nombre={item.icon} className="h-[18px] w-[18px]" />
        )}
        {colapsado ? (
          <>
            {badge !== undefined && badge > 0 ? (
              <span
                className={`absolute right-1 top-0.5 grid h-4 min-w-4 place-items-center rounded-full px-0.5 text-[9px] font-bold ${
                  colorBadgePorRuta[item.to] ?? 'bg-primary text-white'
                }`}
              >
                {badge}
              </span>
            ) : (
              punto && <span className={`absolute right-2 top-1.5 h-1.5 w-1.5 rounded-full ${punto.solido}`} />
            )}
          </>
        ) : (
          <>
            <span className="truncate">{item.label}</span>
            {punto && (
              <span className="relative ml-auto grid h-5 w-5 shrink-0 place-items-center">
                <span className={`absolute h-2.5 w-2.5 rounded-full blur-[2px] ${punto.halo}`} />
                <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${punto.solido}`} />
              </span>
            )}
            {badge !== undefined && (
              <span
                className={`ml-auto grid h-5 min-w-5 place-items-center rounded-full px-1 text-[10px] font-bold ${
                  badge > 0 ? colorBadgePorRuta[item.to] ?? 'bg-primary text-white' : 'bg-surface-3 text-faint'
                }`}
              >
                {badge}
              </span>
            )}
          </>
        )}
      </NavLink>
    );
  };

  return (
    <aside
      aria-hidden={cajon && !abierto ? true : undefined}
      className={`flex shrink-0 flex-col border-r border-border bg-surface duration-200 ${
        cajon
          ? `fixed inset-y-0 left-0 z-40 w-64 max-w-[85vw] shadow-pop transition-[transform,visibility] ${
              abierto ? 'translate-x-0' : 'invisible -translate-x-full'
            }`
          : `relative transition-[width] ${colapsado ? 'w-16' : 'w-60'}`
      }`}
    >
      {/* Cabecera: click en el logo/nombre abre el menú del proyecto (cambiar de proyecto o salir). */}
      <div ref={menuRef} className={`relative pt-5 ${colapsado ? 'px-2' : 'px-3'}`}>
        <div className="flex items-center">
        <button
          type="button"
          onClick={() =>
            setMenuProyecto((v) => {
              const abrir = !v;
              if (abrir && enTauri()) void cargarWorkspacesYProyectos();
              return abrir;
            })
          }
          title="Tus proyectos o salir"
          aria-expanded={menuProyecto}
          className={`flex min-w-0 items-center gap-2.5 rounded-xl py-1.5 text-left transition ${
            colapsado ? 'w-full justify-center px-0 hover:bg-surface-3' : 'w-full justify-center border border-border/60 bg-surface-2 px-2 hover:bg-surface-3'
          }`}
        >
          {/* Logo: la B de ramas (la misma de la animación de inicio y del ícono de la pestaña). */}
          <img src={logoB} alt="" aria-hidden="true" className="h-9 w-9 shrink-0 object-contain" />
          {!colapsado && (
            <>
              <div className="min-w-0 leading-tight">
                <div className="text-lg font-bold text-text">
                  Branch<span className="text-green-400">Board</span>
                </div>
                <div className="truncate font-mono text-xs text-faint">{proyectoActual || 'Sin proyecto'}</div>
              </div>
              {/* La flecha va centrada en altura respecto a toda la cabecera (logo + nombre + proyecto). */}
              <svg
                viewBox="0 0 20 20"
                className={`h-4 w-4 text-muted transition-transform ${menuProyecto ? 'rotate-180' : ''}`}
                fill="none"
                stroke="currentColor"
                strokeWidth="2.2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <path d="M5.5 8l4.5 4.5L14.5 8" />
              </svg>
            </>
          )}
        </button>
        </div>
        {menuProyecto && (
          <div
            className={`absolute top-full z-50 mt-1 w-64 origin-top animate-scale-in overflow-hidden rounded-xl border border-border bg-surface-2 py-1 shadow-pop ${
              colapsado ? 'left-2' : 'left-3'
            }`}
          >
            {/* Tus proyectos: solo los que ya usan BranchBoard en este equipo. Los que hay que clonar o
                configurar por primera vez van en "Nuevo proyecto". Cada uno tiene "⋮" con Abrir proyecto (si
                no es el abierto) y Cerrar proyecto, que lo quita de esta lista. */}
            <div className="px-3 pb-1 pt-2 text-[10px] font-semibold uppercase tracking-wide text-faint">Tus proyectos</div>
            {unoPorRepo(
              workspaces.filter((ws) => ws.tiene_db_branchboard),
              workspaceActual
            )
              .filter((ws) => ws.nombre === workspaceActual || !ocultos.includes(idProyecto({ tipo: 'unity', ruta: ws.ruta })))
              .map((ws) =>
                filaProyecto({
                  clave: idProyecto({ tipo: 'unity', ruta: ws.ruta }),
                  nombre: nombreDeRepo(ws),
                  detalle: ws.ruta,
                  detalleMono: true,
                  actual: ws.nombre === workspaceActual,
                  abrir: () => void abrirWorkspace(ws),
                })
              )}
            {delServidor
              .filter((p) => esElAbierto(p) || !ocultos.includes(idProyecto({ tipo: 'servidor', id: p.id })))
              .map((p) =>
                filaProyecto({
                  clave: idProyecto({ tipo: 'servidor', id: p.id }),
                  nombre: esElAbierto(p) ? proyectoActual : p.nombre,
                  detalle: `BranchBoard · ${p.rol}`,
                  actual: esElAbierto(p),
                  abrir: () => void abrirDelServidor(p),
                })
              )}
            <button
              type="button"
              className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-primary transition hover:bg-surface-3"
              onClick={() => {
                setMenuProyecto(false);
                abrirVentana('cargar');
              }}
            >
              <Icono nombre="descargar" className="h-4 w-4" /> Cargar proyecto
            </button>
            <button
              type="button"
              className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-primary transition hover:bg-surface-3"
              onClick={() => {
                setMenuProyecto(false);
                if (enTauri()) void cargarWorkspacesYProyectos();
                setErrorNuevoProyecto(null);
                setNuevoProyecto(true);
              }}
            >
              <Icono nombre="mas" className="h-4 w-4" /> Nuevo proyecto
            </button>
            <div className="my-1 border-t border-border" />
            <button
              type="button"
              className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-text transition hover:bg-surface-3"
              onClick={() => {
                setMenuProyecto(false);
                if (cmSesionActiva) void reconectarUnityVc();
                else abrirVentana('unity');
              }}
            >
              {cmSesionActiva ? 'Reconectar con Unity VC' : 'Conectar con Unity VC'}
            </button>
            <button
              type="button"
              className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-text transition hover:bg-surface-3"
              onClick={() => {
                setMenuProyecto(false);
                setConfirmarCerrarSesion(true);
              }}
            >
              Cerrar sesión
            </button>
            <button
              type="button"
              className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-red-300 transition hover:bg-red-500/10"
              onClick={() => {
                setMenuProyecto(false);
                setConfirmarSalir(true);
              }}
            >
              <Icono nombre="apagar" className="h-4 w-4" /> Salir de la app
            </button>
          </div>
        )}
      </div>

      <div className="pb-3" />
      {!cajon && botonToggle}

      {/* Contraído: solo los íconos (centrados, con el nombre al pasar el mouse); el número o el punto
          de aviso van como una marca pequeña en la esquina del ícono. Expandido: secciones con título. */}
      <nav className={`flex-1 overflow-y-auto pb-3 ${colapsado ? 'px-2' : 'px-3'}`}>
        <div className="space-y-0.5">
          {renderItem({ to: '/proyecto', icon: '', label: proyectoActual })}
          {renderItem({ to: '/chat', icon: 'chat', label: 'Chat' })}
        </div>
        {SECCIONES.map((sec) => (
          <div key={sec.titulo} className="mt-4">
            {colapsado ? (
              <div className="mx-2 mb-2 border-t border-border" />
            ) : (
              <div className="mb-1 px-3 text-[10px] font-semibold uppercase tracking-wider text-faint">{sec.titulo}</div>
            )}
            <div className="space-y-0.5">{sec.items.map(renderItem)}</div>
          </div>
        ))}
      </nav>

      {/* Papelera y Ajustes, abajo y separados del resto. */}
      <div className={`space-y-0.5 border-t border-border py-2 ${colapsado ? 'px-2' : 'px-3'}`}>{ABAJO.map(renderItem)}</div>

      {!colapsado && !enTauri() && (
        // Solo en el navegador: en la app de escritorio los datos son los del proyecto.
        <div className="border-t border-border px-4 py-3 text-[11px] text-faint">
          Mockup UI · datos en memoria
        </div>
      )}
      <Modal
        open={nuevoProyecto}
        onClose={cerrarNuevo}
        title="Nuevo proyecto"
        subtitle="Trae un proyecto de Unity VC que ya tienes en este equipo, o crea uno nuevo"
        size="md"
      >
          <div className="space-y-5 text-sm">
            {errorNuevoProyecto && (
              <div className="rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">
                {errorNuevoProyecto}
              </div>
            )}
            <div>
              <div className="mb-1.5 text-[11px] font-semibold uppercase tracking-wide text-faint">
                Traer un proyecto local de Unity VC
              </div>
              {sinBranchBoard.length === 0 ? (
                <p className="text-[12px] text-faint">No tienes proyectos de Unity VC en este equipo que no estén ya en BranchBoard.</p>
              ) : (
                <div className="space-y-1.5">
                  {sinBranchBoard.map((ws) => {
                    const trayendoEste = ocupadoNuevo === ws.ruta;
                    return (
                      <button
                        key={ws.repo || ws.ruta}
                        type="button"
                        disabled={ocupadoNuevo !== null}
                        className="flex w-full items-center gap-3 rounded-lg border border-border bg-surface-2 px-3 py-2 text-left transition hover:border-primary disabled:opacity-60"
                        onClick={() => setPorTraer(ws)}
                      >
                        <span className="min-w-0 flex-1">
                          <span className="block truncate font-medium text-text">{nombreDeRepo(ws)}</span>
                          <span className="block truncate font-mono text-[10px] text-faint">{ws.ruta}</span>
                        </span>
                        <span className="shrink-0 text-[11px] text-primary">
                          {trayendoEste ? 'Configurando…' : 'Traer'}
                        </span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
            <div className="border-t border-border pt-4">
              <div className="mb-1.5 text-[11px] font-semibold uppercase tracking-wide text-faint">
                Crear un proyecto nuevo
              </div>
              <p className="mb-2 text-[12px] text-muted">
                Para un proyecto que todavía no está en Unity VC: se crea su repositorio y su carpeta, y quedas como
                Administrador.
              </p>
              <div className="space-y-2">
                {enTauri() && proyectosUnity.length > 0 && (
                  <label className="block">
                    <span className="mb-1 block text-[11px] font-semibold text-faint">Proyecto en Unity Cloud</span>
                    <select
                      className="input"
                      disabled={ocupadoNuevo !== null}
                      value={proyectoUnityEfectivo}
                      onChange={(e) => {
                        setProyectoUnityNuevo(e.target.value);
                        setErrorNuevoProyecto(null);
                      }}
                    >
                      {proyectosUnity.map((p) => (
                        <option key={p} value={p}>
                          {p}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <input
                  className="input"
                  placeholder="Nombre del proyecto"
                  disabled={ocupadoNuevo !== null}
                  value={nombreNuevo}
                  onChange={(e) => {
                    setNombreNuevo(e.target.value);
                    setErrorNuevoProyecto(null);
                  }}
                />
                <SelectorCarpeta
                  value={carpetaNueva}
                  disabled={ocupadoNuevo !== null}
                  onChange={(v) => {
                    setCarpetaNueva(v);
                    setErrorNuevoProyecto(null);
                  }}
                  placeholder="Carpeta donde se creará el proyecto"
                />
                <button
                  type="button"
                  className="btn-primary btn-sm w-full"
                  disabled={
                    ocupadoNuevo !== null ||
                    !nombreNuevo.trim() ||
                    !carpetaNueva.trim() ||
                    workspaces.some((w) => w.nombre.toLowerCase() === nombreNuevo.trim().toLowerCase())
                  }
                  onClick={async () => {
                    const nombre = nombreNuevo.trim();
                    if (!enTauri()) {
                      setWorkspaces([
                        ...workspaces,
                        {
                          nombre,
                          repo: `${nombre}@MIGUELMEZA`,
                          ruta: `${carpetaNueva.trim().replace(/\\$/, '')}\\${nombre}`,
                          tiene_db_branchboard: true,
                        },
                      ]);
                      setRolActual('Administrador');
                      entrarAProyecto(nombre);
                      showToast(`Proyecto ${nombre} creado — eres su Administrador`);
                      cerrarNuevo();
                      return;
                    }
                    setOcupadoNuevo('creando');
                    setErrorNuevoProyecto(null);
                    try {
                      const res = await api.crearProyecto(
                        nombre,
                        carpetaNueva.trim(),
                        proyectoUnityEfectivo || undefined
                      );
                      setWorkspaces([
                        ...workspaces.filter((w) => normalizada(w.ruta) !== normalizada(res.workspace.ruta)),
                        res.workspace,
                      ]);
                      if (res.entrada.estado === 'dentro') {
                        setEmail(res.entrada.email);
                        setRolActual(res.entrada.rol);
                        entrarAProyecto(res.entrada.proyecto, res.workspace.nombre, undefined, { tipo: 'unity', ruta: res.workspace.ruta });
                        showToast(`Proyecto ${res.workspace.nombre} creado — eres su ${res.entrada.rol}`);
                        setNombreNuevo('');
                        setNuevoProyecto(false);
                      }
                    } catch (e) {
                      setErrorNuevoProyecto(mensajeDeError(e));
                    } finally {
                      setOcupadoNuevo(null);
                    }
                  }}
                >
                  {ocupadoNuevo === 'creando' ? 'Creando el repositorio y la carpeta…' : 'Crear proyecto'}
                </button>
              </div>
            </div>
          </div>
      </Modal>
      <Modal
        open={porTraer !== null}
        onClose={() => setPorTraer(null)}
        title={`¿Configurar ${porTraer ? nombreDeRepo(porTraer) : ''} en BranchBoard?`}
        size="sm"
        footer={
          <div className="flex w-full justify-end gap-2">
            <button type="button" className="btn-ghost btn-sm" onClick={() => setPorTraer(null)}>
              Cancelar
            </button>
            <button
              type="button"
              className="btn-primary btn-sm"
              onClick={() => {
                const ws = porTraer;
                setPorTraer(null);
                if (ws) void traer(ws);
              }}
            >
              Configurar
            </button>
          </div>
        }
      >
        <p className="text-sm text-muted">
          Se crean sus datos de BranchBoard en este equipo y una llave de Administrador nueva. Si este proyecto ya
          usó BranchBoard antes (en este u otro equipo), restaura sus datos en vez de configurarlo de nuevo.
        </p>
      </Modal>
      <Modal
        open={confirmarCerrarSesion}
        onClose={() => setConfirmarCerrarSesion(false)}
        title="¿Cerrar sesión?"
        size="sm"
        footer={
          <div className="flex w-full justify-end gap-2">
            <button type="button" className="btn-ghost btn-sm" onClick={() => setConfirmarCerrarSesion(false)}>
              Cancelar
            </button>
            <button
              type="button"
              className="btn-danger btn-sm"
              onClick={() => {
                setConfirmarCerrarSesion(false);
                cerrarSesion();
              }}
            >
              Cerrar sesión
            </button>
          </div>
        }
      >
        <p className="text-sm text-muted">
          Saldrás del proyecto y volverás a la pantalla de inicio de sesión de BranchBoard. Tu sesión de Unity VC en
          este equipo no se cierra.
        </p>
      </Modal>
      <Modal
        open={confirmarSalir}
        onClose={() => setConfirmarSalir(false)}
        title="¿Salir de BranchBoard?"
        size="sm"
        footer={
          <div className="flex w-full justify-end gap-2">
            <button type="button" className="btn-ghost btn-sm" onClick={() => setConfirmarSalir(false)}>
              Cancelar
            </button>
            <button type="button" className="btn-danger btn-sm" onClick={salir}>
              Salir
            </button>
          </div>
        }
      >
        <p className="text-sm text-muted">Se cierra la app.</p>
      </Modal>
    </aside>
  );
}
