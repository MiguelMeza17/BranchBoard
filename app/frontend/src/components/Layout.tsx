import { Suspense, useEffect, useRef, useState } from 'react';
import { Outlet, useLocation, useNavigate } from 'react-router-dom';
import { PANTALLA_ANGOSTA, useMediaQuery } from '../lib/useMediaQuery';
import { Sidebar } from './Sidebar';
import { Topbar } from './Topbar';
import { useStore } from '../store/useStore';
import { Toast } from './Toast';
import { useRevisarSolicitudes } from './SolicitarAcceso';
import { IrAlAviso, PermisoAvisos } from './Avisos';
import { AlertaRamaAjena } from './AlertaRamaAjena';
import { AvisoSinProyecto, useSinProyecto, VentanasProyecto } from './SinProyecto';

const CLAVE_SIDEBAR = 'branchboard.sidebarColapsado';

function leerColapsado(): boolean {
  try {
    return localStorage.getItem(CLAVE_SIDEBAR) === '1';
  } catch {
    return false;
  }
}

// Al entrar a un proyecto, mientras llegan sus tareas: el esqueleto del tablero (columnas con tarjetas
// grises que brillan) en vez de una página vacía o un giro. Ocupa lo mismo que el tablero, sin saltos.
function CargandoProyecto() {
  return (
    <div role="status" aria-label="Cargando el proyecto" className="animate-fade-in">
      <div className="mb-6 flex items-center justify-between gap-4">
        <div className="space-y-2">
          <div className="esqueleto h-6 w-48 rounded-lg" />
          <div className="esqueleto h-4 w-72 max-w-[60vw] rounded-lg" />
        </div>
        <div className="esqueleto hidden h-9 w-32 rounded-lg sm:block" />
      </div>
      <div className="flex gap-4 overflow-hidden">
        {[3, 2, 2, 1].map((tarjetas, i) => (
          <div key={i} className="flex min-w-[280px] flex-1 flex-col">
            <div className="mb-3 flex items-center gap-2 px-1">
              <span className="esqueleto h-2.5 w-2.5 rounded-full" />
              <span className="esqueleto h-4 w-24 rounded" />
            </div>
            <div className="flex-1 space-y-3 rounded-2xl border border-border p-3" style={{ minHeight: 200 }}>
              {Array.from({ length: tarjetas }, (_, j) => (
                <div key={j} className="esqueleto h-[88px] rounded-xl" />
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

// Primera vez que se abre una pantalla pesada (Branches, gráficas): un esqueleto mientras llega su código.
// Mientras se abre un proyecto (o el último al iniciar), solo en el área central: el menú y la barra
// siguen a la vista, así no parece que la app se colgó ni se queda la pantalla vacía.
function AbriendoProyecto({ nombre }: { nombre: string | null }) {
  return (
    <div role="status" className="mx-auto flex max-w-xl flex-col items-center gap-4 py-24 text-center animate-fade-in">
      <span className="h-8 w-8 animate-spin rounded-full border-[3px] border-primary border-t-transparent" aria-hidden="true" />
      <p className="text-sm font-medium text-text">{nombre ? `Abriendo ${nombre}…` : 'Abriendo tu último proyecto…'}</p>
      <p className="text-xs text-faint">Puede tardar unos segundos mientras se consulta Unity VC y el servidor.</p>
    </div>
  );
}

function CargandoPantalla() {
  return (
    <div role="status" aria-label="Cargando" className="animate-fade-in space-y-4">
      <div className="esqueleto h-6 w-48 rounded-lg" />
      <div className="esqueleto h-[50vh] rounded-2xl" />
    </div>
  );
}

/**
 * «Actualizando…» discreto cuando llegan cambios (del servidor cada 5 s, de Unity VC cada 15 s o de
 * una acción): sube `versionDatos` y las pantallas vuelven a leer. Se muestra mientras esas lecturas
 * siguen en curso, al menos 600 ms para que no sea un parpadeo, y nunca tapa ni empuja el contenido.
 * Si el servidor revisó y no había nada, `versionDatos` no cambia y no aparece.
 */
function IndicadorSincronizacion() {
  const versionDatos = useStore((s) => s.versionDatos);
  const enCurso = useStore((s) => s.cargasEnCurso > 0);
  const [visible, setVisible] = useState(false);
  const desde = useRef(0);
  const inicial = useRef(versionDatos);
  useEffect(() => {
    if (versionDatos === inicial.current) return;
    desde.current = Date.now();
    setVisible(true);
  }, [versionDatos]);
  useEffect(() => {
    if (!visible || enCurso) return;
    const t = window.setTimeout(() => setVisible(false), Math.max(0, 600 - (Date.now() - desde.current)));
    return () => window.clearTimeout(t);
  }, [visible, enCurso, versionDatos]);
  return (
    <div className="pointer-events-none relative z-20 h-0" aria-hidden={!visible}>
      <div
        className={`barra-sincronizacion absolute inset-x-0 top-0 h-0.5 overflow-hidden transition-opacity duration-300 ${
          visible ? 'opacity-100' : 'opacity-0'
        }`}
      />
      <div
        className={`absolute right-3 top-2 flex items-center gap-1.5 rounded-full border border-border bg-surface/90 px-2.5 py-1 text-[11px] text-muted shadow-card backdrop-blur transition-[opacity,transform] duration-300 sm:right-5 ${
          visible ? 'translate-y-0 opacity-100' : '-translate-y-1 opacity-0'
        }`}
      >
        <span className="h-2.5 w-2.5 animate-spin rounded-full border border-border border-t-primary" />
        Actualizando…
      </div>
    </div>
  );
}

export function Layout() {
  const [colapsado, setColapsado] = useState(leerColapsado);
  // En pantalla angosta (celular, tablet en vertical) el menú es un cajón que se abre con el botón
  // de la barra superior y se cierra al elegir una página o tocar fuera.
  const angosta = useMediaQuery(PANTALLA_ANGOSTA);
  const [menuAbierto, setMenuAbierto] = useState(false);
  const { pathname } = useLocation();
  const sinProyecto = useSinProyecto();
  const tareasCargadas = useStore((s) => s.tareasCargadas);
  const restaurandoProyecto = useStore((s) => s.restaurandoProyecto);
  const abriendoProyecto = useStore((s) => s.abriendoProyecto);
  useEffect(() => setMenuAbierto(false), [pathname, angosta]);
  useRevisarSolicitudes();

  const toggleSidebar = () => {
    setColapsado((c) => {
      try {
        localStorage.setItem(CLAVE_SIDEBAR, c ? '0' : '1');
      } catch {
        // sin almacenamiento: el estado solo dura la sesión
      }
      return !c;
    });
  };

  return (
    // Al pasar del login a la app, la app entra con un fundido corto.
    <div className="flex h-screen overflow-hidden bg-bg animate-fade-in">
      <IrAlAviso />
      <PermisoAvisos />
      {angosta && menuAbierto && (
        <div
          className="fixed inset-0 z-30 bg-black/60 animate-fade-in"
          onClick={() => setMenuAbierto(false)}
          aria-hidden="true"
        />
      )}
      <Sidebar
        colapsado={!angosta && colapsado}
        onToggle={toggleSidebar}
        cajon={angosta}
        abierto={menuAbierto}
      />
      <div className="flex min-w-0 flex-1 flex-col">
        <Topbar onMenu={angosta ? () => setMenuAbierto((v) => !v) : undefined} />
        <AvisoVersionNueva />
        <AvisoUnityCaducada />
        {!sinProyecto && tareasCargadas && <IndicadorSincronizacion />}
        <main className="flex-1 overflow-y-auto">
          {/* Con el menú contraído, el contenido gana el ancho que liberó el menú (240px). */}
          <div className={`mx-auto px-3 py-4 sm:px-6 sm:py-6 ${colapsado ? 'max-w-[1640px]' : 'max-w-[1400px]'}`}>
            {/* Sin proyecto todas las páginas dicen lo mismo: entra a uno o créalo. Menos Ajustes, que deja
                actualizar la app sin abrir ninguno. */}
            {abriendoProyecto || (sinProyecto && restaurandoProyecto) ? (
              <AbriendoProyecto nombre={abriendoProyecto} />
            ) : sinProyecto && pathname === '/ajustes' ? (
              <Outlet />
            ) : sinProyecto ? (
              <AvisoSinProyecto />
            ) : !tareasCargadas ? (
              <CargandoProyecto />
            ) : (
              // key: al cambiar de pantalla, la nueva entra con un fundido corto en vez de aparecer de golpe.
              // Solo el primer tramo de la ruta: esas pantallas ya se montaban de nuevo; una misma pantalla
              // con otro parámetro (ej. otra categoría) conserva su estado como antes.
              <div key={pathname.split('/')[1]} className="animate-fade-in">
                <AlertaRamaAjena />
                <Suspense fallback={<CargandoPantalla />}>
                  <Outlet />
                </Suspense>
              </div>
            )}
          </div>
        </main>
      </div>
      <VentanasProyecto />
      <Toast />
    </div>
  );
}

/** Hay una versión nueva (se mira al abrir la app y cada hora). En Ajustes no sale: ahí ya está el botón. */
function AvisoVersionNueva() {
  const version = useStore((s) => s.actualizacion?.version_nueva);
  const pospuesta = useStore((s) => s.versionPospuesta);
  const posponer = useStore((s) => s.posponerVersionNueva);
  const navigate = useNavigate();
  const { pathname } = useLocation();
  if (!version || version === pospuesta || pathname === '/ajustes') return null;
  return (
    <div
      role="status"
      className="flex flex-wrap items-center justify-between gap-2 border-b border-primary/40 bg-primary-soft px-3 py-2 text-xs sm:px-5"
    >
      <span className="font-medium text-text">
        Hay una versión nueva de BranchBoard: <span className="font-mono">{version}</span>
      </span>
      <span className="flex shrink-0 gap-2">
        <button type="button" className="btn-ghost btn-sm" onClick={posponer}>
          Más tarde
        </button>
        <button type="button" className="btn-primary btn-sm" onClick={() => navigate('/ajustes')}>
          Ver actualización
        </button>
      </span>
    </div>
  );
}

/**
 * La sesión de Unity VC caducó (~1 h) mientras se trabajaba (#124): la persona sigue en el proyecto y
 * este aviso le ofrece reconectar. Lo que necesita Unity VC falla con su mensaje hasta entonces.
 */
function AvisoUnityCaducada() {
  const caducada = useStore((s) => s.sesionUnityVcCaducada);
  const proyectoLocal = useStore((s) => s.proyectoLocal);
  const reconectar = useStore((s) => s.reconectarUnityVc);
  const [reconectando, setReconectando] = useState(false);
  if (!caducada || proyectoLocal) return null;
  return (
    <div
      role="status"
      className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-surface-2 px-3 py-2 text-xs sm:px-5"
    >
      <span className="text-muted">
        <span className="font-medium text-text">Tu sesión de Unity VC caducó.</span> Puedes seguir con tus
        tareas; crear ramas, enviar cambios y unirlos espera hasta que reconectes.
      </span>
      <button
        type="button"
        className="btn-primary btn-sm shrink-0"
        disabled={reconectando}
        onClick={() => {
          setReconectando(true);
          void reconectar().finally(() => setReconectando(false));
        }}
      >
        {reconectando ? 'Reconectando…' : 'Reconectar'}
      </button>
    </div>
  );
}
