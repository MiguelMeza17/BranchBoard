import { useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { api } from '../lib/api';
import { avatarColor, iniciales } from '../lib/ui';
import { useStore } from '../store/useStore';
import { ROLES, type Rol } from '../types';
import { Avatar } from './primitives';
import { NotificationsPanel } from './NotificationsPanel';
import { useSolicitudes } from '../store/useSolicitudes';
import { AbrirEnUnityModal } from './AbrirEnUnityModal';
import { Icono } from './Icono';
import { InterruptorTema } from './InterruptorTema';

/**
 * "N cambios pendientes de enviar" (#238): los cambios de este equipo que todavía no llegaron al
 * servidor (sin internet, sin sesión…). Se actualiza con cada intento de subida del backend. Con 0 no se
 * muestra.
 */
function CambiosPendientes() {
  const [pendientes, setPendientes] = useState(0);
  const [rechazados, setRechazados] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [pausado, setPausado] = useState(false);

  useEffect(() => {
    let activo = true;
    api
      .eventosPorSubir()
      .then((n) => activo && setPendientes(n))
      .catch(() => {});
    const dejar = api.alBandejaSalida((estado) => {
      setPendientes(estado.pendientes);
      setRechazados(estado.rechazados);
      setError(estado.error);
      setPausado(estado.servidor_pausado);
    });
    return () => {
      activo = false;
      void dejar.then((f) => f());
    };
  }, []);

  if (pendientes === 0 && rechazados === 0) return null;
  const partes = [
    pausado && 'Servidor pausado',
    pendientes > 0 &&
      `${pendientes} ${pendientes === 1 ? 'cambio pendiente' : 'cambios pendientes'} de enviar`,
    rechazados > 0 &&
      `${rechazados} ${rechazados === 1 ? 'cambio rechazado' : 'cambios rechazados'} por el servidor`,
  ].filter(Boolean);
  const texto = partes.join(' · ');
  const detalle = [
    pausado
      ? 'El servidor de BranchBoard se pausó por falta de uso (plan gratis de Supabase). Quien administra la cuenta de Supabase lo reactiva con "Resume project"; mientras tanto puedes seguir trabajando y los cambios se envían solos al reactivarlo.'
      : pendientes > 0 &&
        (error ? `Pendientes: ${error}` : 'Los pendientes se envían solos cuando hay conexión.'),
    rechazados > 0 &&
      'Los rechazados no se reintentan (por ejemplo, tu rol ya no permite ese cambio): los demás ven el proyecto sin ellos.',
  ]
    .filter(Boolean)
    .join(' ');
  return (
    <span
      className="flex items-center gap-1.5 rounded-lg border border-border bg-surface-2 px-2.5 py-1.5 text-xs text-muted"
      title={`${texto}. ${detalle}`}
      role="status"
    >
      <span
        className={`h-2 w-2 shrink-0 rounded-full ${rechazados > 0 || pausado ? 'bg-red-400' : 'bg-amber-400'}`}
        aria-hidden="true"
      />
      <span className="hidden sm:inline">{texto}</span>
      <span className="sm:hidden">{pendientes + rechazados}</span>
    </span>
  );
}

export function Topbar({ onMenu }: { onMenu?: () => void }) {
  const usuarioProyecto = useStore((s) => s.currentUser());
  const cuenta = useStore((s) => s.cuentaBranchBoard);
  const sinProyecto = useStore((s) => !s.proyectoActual);
  const user =
    sinProyecto && cuenta
      ? { ...usuarioProyecto, email: cuenta.correo, nombre: cuenta.nombre, apellido: cuenta.apellido }
      : usuarioProyecto;
  const navigate = useNavigate();
  // Vuelve a pintar la barra en cada cambio de pantalla. `idx` lo lleva el enrutador: 0 es la primera.
  useLocation();
  const hayAnterior = ((window.history.state as { idx?: number } | null)?.idx ?? 0) > 0;
  const vpnOn = useStore((s) => s.vpnOn);
  const vpnInstalado = useStore((s) => s.vpnInstalado);
  const vpnCargando = useStore((s) => s.vpnCargando);
  const vpnInstalando = useStore((s) => s.vpnInstalando);
  const toggleVpn = useStore((s) => s.toggleVpn);
  const instalarWarp = useStore((s) => s.instalarWarp);
  const setRolActual = useStore((s) => s.setRolActual);
  const notifs = useStore((s) => s.notificaciones);
  const email = useStore((s) => s.currentEmail);

  const [showNotifs, setShowNotifs] = useState(false);
  const [abrirUnity, setAbrirUnity] = useState(false);
  const [vistas, setVistas] = useState(false);
  const notifsWrapRef = useRef<HTMLDivElement>(null);
  const notifsPanelRef = useRef<HTMLDivElement>(null);
  const misNotifs = notifs.filter((n) => n.para === email);
  // Las solicitudes de acceso cuentan como sin leer hasta que alguien las responde.
  const solicitudes = useSolicitudes((s) => s.lista.length);
  const noLeidas = misNotifs.filter((n) => !n.leida).length + solicitudes;
  const totalNotifs = misNotifs.length + solicitudes;
  const badgeNum = vistas ? totalNotifs : noLeidas;

  // Cierra al hacer click en cualquier parte fuera del panel. El panel vive en un
  // portal (document.body), así que hay que revisar tanto el botón como el panel
  // portado — ninguno de los dos depende de un overlay "fixed": el header tiene
  // backdrop-blur, que le crea un containing block propio y recorta los fixed a su franja.
  useEffect(() => {
    if (!showNotifs) return;
    const onClickOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      const dentroBoton = notifsWrapRef.current?.contains(target);
      const dentroPanel = notifsPanelRef.current?.contains(target);
      if (!dentroBoton && !dentroPanel) setShowNotifs(false);
    };
    document.addEventListener('mousedown', onClickOutside);
    return () => document.removeEventListener('mousedown', onClickOutside);
  }, [showNotifs]);

  return (
    <>
    {/* whitespace-nowrap: los botones nunca parten su texto en dos renglones (se desbordaban de la
        barra). Si no cabe, el grupo de la izquierda se desplaza en horizontal; el de la derecha no se encoge. */}
    <header className="flex h-14 shrink-0 items-center justify-between gap-2 whitespace-nowrap border-b border-border bg-surface/80 px-2 backdrop-blur sm:gap-4 sm:px-5">
      {/* VPN switch */}
      <div className="flex min-w-0 items-center gap-2 overflow-x-auto [scrollbar-width:none] sm:gap-3">
        {/* Pantalla angosta: abre el menú lateral (cajón). */}
        {onMenu && (
          <button
            type="button"
            onClick={onMenu}
            aria-label="Menú"
            className="grid h-9 w-9 shrink-0 place-items-center rounded-lg border border-border bg-surface-2 text-text transition hover:border-border-strong"
          >
            <svg
              viewBox="0 0 20 20"
              className="h-[18px] w-[18px]"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d="M3.5 5.5h13M3.5 10h13M3.5 14.5h13" />
            </svg>
          </button>
        )}
        {/* Regresa a donde estaba, desde cualquier pantalla. */}
        {hayAnterior && (
          <button type="button" className="btn-outline btn-sm shrink-0" onClick={() => navigate(-1)}>
            ← Volver
          </button>
        )}
        <button
          onClick={() => void toggleVpn()}
          disabled={!vpnInstalado || vpnCargando || vpnInstalando}
          className="flex shrink-0 items-center gap-2 rounded-lg border border-border bg-surface-2 px-2.5 py-1.5 text-xs font-medium transition hover:border-border-strong disabled:cursor-not-allowed disabled:opacity-50"
          title={vpnInstalado ? 'Conexión VPN (Cloudflare WARP)' : 'Cloudflare WARP no está instalado'}
        >
          <span
            className={`relative inline-flex h-4 w-7 items-center rounded-full transition-colors ${
              vpnInstalado && vpnOn ? 'bg-done' : 'bg-faint'
            }`}
          >
            <span
              className={`inline-block h-3 w-3 transform rounded-full bg-white transition-transform ${
                vpnInstalado && vpnOn ? 'translate-x-3.5' : 'translate-x-0.5'
              }`}
            />
          </span>
          <span className={vpnInstalado && vpnOn ? 'text-green-300' : 'text-muted'}>
            <span className="hidden sm:inline">VPN</span>
            <span className="hidden md:inline">
              {' '}
              {!vpnInstalado ? 'no instalada' : vpnCargando ? 'cambiando…' : vpnOn ? 'conectada' : 'apagada'}
            </span>
          </span>
        </button>
        {!vpnInstalado && (
          <button
            type="button"
            onClick={() => void instalarWarp()}
            disabled={vpnInstalando}
            className="btn-ghost btn-sm shrink-0 text-xs text-primary underline disabled:opacity-60"
            title="Instalar Cloudflare WARP"
          >
            {vpnInstalando ? 'Instalando WARP…' : 'Instalar WARP'}
          </button>
        )}

        <button
          className="btn-outline btn-sm shrink-0"
          onClick={() => setAbrirUnity(true)}
          title="Abrir en Unity"
          aria-label="Abrir en Unity"
        >
          <Icono nombre="unity" className="h-3.5 w-3.5" />
          <span className="hidden sm:inline">Abrir en Unity</span>
        </button>
      </div>

      <div className="flex shrink-0 items-center gap-2 sm:gap-3">
        {!sinProyecto && <CambiosPendientes />}
        {/* Solo para el mockup (se quita en la app real): "Ver como". */}
        {/* Role selector (simula autenticación) */}
        {!sinProyecto && (
        <label className="flex items-center gap-2 rounded-lg border border-border bg-surface-2 px-2.5 py-1.5 text-xs">
          <span className="hidden text-faint md:inline">Ver como</span>
          <select
            aria-label="Ver como"
            className="max-w-[4.75rem] truncate bg-transparent font-medium text-text outline-none sm:max-w-none"
            value={user.rol}
            onChange={(e) => setRolActual(e.target.value as Rol)}
          >
            {ROLES.map((r) => (
              <option key={r} value={r} className="bg-surface text-text">
                {r}
              </option>
            ))}
          </select>
        </label>
        )}

        {/* En pantalla angosta no cabe: queda en Ajustes → Apariencia. */}
        <InterruptorTema className="hidden sm:inline-flex" />

        {/* Notifications */}
        <div className="relative" ref={notifsWrapRef}>
          <button
            className="relative grid h-9 w-9 place-items-center rounded-lg border border-border bg-surface-2 text-base transition hover:border-border-strong"
            onClick={() => {
              setShowNotifs((v) => !v);
              setVistas(true);
            }}
            aria-label={noLeidas > 0 ? `Notificaciones, ${noLeidas} sin leer` : 'Notificaciones'}
          >
            <Icono nombre="campana" className="h-[18px] w-[18px]" />
            {badgeNum > 0 && (
              <span className="absolute -right-1 -top-1 h-4 w-4 rounded-full bg-primary">
                <span className="absolute inset-0 flex translate-x-[-0.1px] translate-y-[0.5px] items-center justify-center text-[11px] font-bold leading-none text-white">
                  {badgeNum > 99 ? '99+' : badgeNum}
                </span>
              </span>
            )}
          </button>
          {showNotifs && (
            <NotificationsPanel
              onClose={() => setShowNotifs(false)}
              anchorRef={notifsWrapRef}
              panelRef={notifsPanelRef}
            />
          )}
        </div>

        {/* Identidad: todo el recuadro (iniciales, nombre y rol) lleva a tu perfil. */}
        <button
          type="button"
          onClick={() => navigate(`/perfil/${encodeURIComponent(user.email)}`)}
          title="Ver tu perfil"
          className="flex items-center gap-2.5 rounded-lg border border-border bg-surface-2 p-1 text-left transition hover:border-border-strong hover:bg-surface-3 sm:pr-3"
        >
          <span
            className="grid h-[30px] w-[30px] shrink-0 place-items-center rounded-full text-[11px] font-semibold text-white ring-1 ring-black/20"
            style={{ background: avatarColor(user.email) }}
          >
            {iniciales(user.nombre, user.apellido)}
          </span>
          <span className="hidden leading-tight sm:block">
            <span className="block text-xs font-semibold text-text">
              {user.nombre} {user.apellido}
            </span>
            {!sinProyecto && <span className="block font-mono text-[10px] text-faint">{user.rol}</span>}
          </span>
        </button>
      </div>
    </header>
    {/* Fuera del header: su backdrop-blur atraparía a la ventana (position: fixed) dentro de la barra. */}
    <AbrirEnUnityModal open={abrirUnity} onClose={() => setAbrirUnity(false)} />
    </>
  );
}
