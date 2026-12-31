import { lazy, useEffect, useState } from 'react';
import { HashRouter, Navigate, Route, Routes } from 'react-router-dom';
import { useStore } from './store/useStore';
import { api, enTauri, EVENTO_SESION_CADUCADA } from './lib/api';
import { useCambiosMcp, useChatYNotificaciones, useEventosServidor, useSincronizacionEventos } from './lib/useSincronizacionEventos';
import { useAvisoActualizacion } from './lib/useAvisoActualizacion';
import { CambiosSinEnviarModal } from './components/CambiosSinEnviarModal';
import { ConflictoMergeModal } from './components/ConflictoMergeModal';
import { Layout } from './components/Layout';
import { RecuperarGuardadosModal } from './components/CambiosGuardados';
import { SplashScreen } from './components/SplashScreen';
import { AccesoProyecto } from './components/AccesoProyecto';
import { ModalSolicitarAcceso } from './components/SolicitarAcceso';
import { ScrumBoard } from './pages/ScrumBoard';
import { ListaTareas } from './pages/ListaTareas';
import { Planificacion } from './pages/Planificacion';
import { Revision } from './pages/Revision';
import { Pendientes } from './pages/Pendientes';
import { Papelera } from './pages/Papelera';
import { Categorias } from './pages/Categorias';
import { CategoriaScrum } from './pages/CategoriaScrum';
import { Ajustes } from './pages/Ajustes';
import { PerfilUsuario } from './pages/PerfilUsuario';
import { Usuarios } from './pages/Usuarios';
import { DocumentosProyecto } from './pages/DocumentosProyecto';
import { Chat } from './pages/Chat';

// Pantallas pesadas (gráficas de chart.js, árbol de ramas de reactflow): se descargan la primera vez que
// se abren, así la app arranca con menos código. Mientras tanto, Layout muestra un esqueleto (Suspense).
const Resumen = lazy(() => import('./pages/Resumen').then((m) => ({ default: m.Resumen })));
const Avance = lazy(() => import('./pages/Avance').then((m) => ({ default: m.Avance })));
const Branches = lazy(() => import('./pages/Branches').then((m) => ({ default: m.Branches })));
const Reportes = lazy(() => import('./pages/Reportes').then((m) => ({ default: m.Reportes })));

export function App() {
  const [showSplash, setShowSplash] = useState(true);
  const cmSesionActiva = useStore((s) => s.cmSesionActiva);
  const accesoCompletado = useStore((s) => s.accesoCompletado);
  const proyectoActual = useStore((s) => s.proyectoActual);
  const revisionEquipo = useStore((s) => s.revisionEquipo);
  const cargarUsuarios = useStore((s) => s.cargarUsuarios);
  useEffect(() => {
    if (enTauri() && accesoCompletado && proyectoActual) void cargarUsuarios();
  }, [accesoCompletado, proyectoActual, revisionEquipo, cargarUsuarios]);
  const showToast = useStore((s) => s.showToast);
  const cargarEstadoWarp = useStore((s) => s.cargarEstadoWarp);
  const cargarEstadoCm = useStore((s) => s.cargarEstadoCm);
  const cargarSesionUnityVc = useStore((s) => s.cargarSesionUnityVc);
  const marcarSesionUnityVcCaducada = useStore((s) => s.marcarSesionUnityVcCaducada);

  useEffect(() => {
    let cancelado = false;
    let dejar: (() => void) | undefined;
    window.addEventListener(EVENTO_SESION_CADUCADA, marcarSesionUnityVcCaducada);
    void api.alSesionUnityVcCaducada(marcarSesionUnityVcCaducada).then((limpiar) => {
      if (cancelado) limpiar();
      else dejar = limpiar;
    });
    return () => {
      cancelado = true;
      dejar?.();
      window.removeEventListener(EVENTO_SESION_CADUCADA, marcarSesionUnityVcCaducada);
    };
  }, [marcarSesionUnityVcCaducada]);

  // Al arrancar la app, consulta en segundo plano WARP (#122), `cm` (#123) y sesión (#124).
  useEffect(() => {
    void cargarEstadoWarp();
    void cargarEstadoCm();
    void cargarSesionUnityVc();
  }, [cargarEstadoWarp, cargarEstadoCm, cargarSesionUnityVc]);

  // Con una sesión de BranchBoard guardada en este equipo (llavero, #236) se entra sin pedir la contraseña.
  // Se lee sin red, así que también funciona sin internet.
  useEffect(() => {
    void api
      .sesionBranchBoard()
      .then((cuenta) => {
        const s = useStore.getState();
        if (cuenta && !s.cuentaBranchBoard && !s.accesoCompletado) s.entrarSinProyecto(cuenta);
      })
      .catch(() => undefined);
  }, []);

  // Con una operación de Unity VC en curso, el backend no deja cerrar la ventana; aquí se avisa por qué.
  useEffect(() => {
    let dejarDeEscuchar: (() => void) | undefined;
    void api
      .alCierreBloqueado(() => showToast('Hay una operación en curso. Espera a que termine para cerrar BranchBoard.', 'info'))
      .then((dejar) => {
        dejarDeEscuchar = dejar;
      });
    return () => dejarDeEscuchar?.();
  }, [showToast]);

  useAvisoActualizacion();

  // Dentro de un proyecto, los cambios de las demás máquinas llegan del servidor (#239).
  useSincronizacionEventos(cmSesionActiva && accesoCompletado);
  useEventosServidor(accesoCompletado && !!proyectoActual);
  useCambiosMcp(accesoCompletado && !!proyectoActual);
  useChatYNotificaciones(accesoCompletado && !!proyectoActual);

  // Debajo de la pantalla de carga va siempre lo que sigue después de ella: sin sesión o sin haber
  // entrado a un proyecto, la pantalla de acceso. Así, al desvanecerse la carga, nunca se ve la
  // interfaz de BranchBoard antes de iniciar sesión.
  const splash = showSplash && <SplashScreen onDone={() => setShowSplash(false)} />;

  // Sin pantalla previa de Unity VC: lo primero es el login de BranchBoard (que también ofrece Unity VC).
  if (!accesoCompletado) {
    return (
      <>
        {splash}
        <AccesoProyecto />
        <ModalSolicitarAcceso />
      </>
    );
  }

  return (
    <>
      {splash}
      <ConflictoMergeModal />
      <CambiosSinEnviarModal />
      <RecuperarGuardadosModal />
      <ModalSolicitarAcceso />
      <HashRouter>
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<Navigate to="/scrum" replace />} />
            <Route path="/proyecto" element={<DocumentosProyecto />} />
            <Route path="/chat" element={<Chat />} />
            <Route path="/chat/:email" element={<Chat />} />
            <Route path="/scrum" element={<ScrumBoard />} />
            <Route path="/resumen" element={<Resumen />} />
            <Route path="/lista" element={<ListaTareas />} />
            <Route path="/planificacion" element={<Planificacion />} />
            <Route path="/avance" element={<Avance />} />
            <Route path="/branches" element={<Branches />} />
            <Route path="/usuarios" element={<Usuarios />} />
            <Route path="/revision" element={<Revision />} />
            <Route path="/pendientes" element={<Pendientes />} />
            <Route path="/papelera" element={<Papelera />} />
            <Route path="/categorias" element={<Categorias />} />
            <Route path="/categorias/:tipo" element={<CategoriaScrum />} />
            <Route path="/reportes" element={<Reportes />} />
            <Route path="/ajustes" element={<Ajustes />} />
            <Route path="/perfil/:email" element={<PerfilUsuario />} />
            <Route path="*" element={<Navigate to="/scrum" replace />} />
          </Route>
        </Routes>
      </HashRouter>
    </>
  );
}
