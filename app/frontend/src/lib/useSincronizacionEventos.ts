import { useEffect } from 'react';
import { useStore } from '../store/useStore';
import { api, enTauri } from './api';

/**
 * Cada cuánto el frontend pide `sincronizar_eventos` mientras la app está abierta (BACKEND.md: 2 minutos).
 * Lo del servidor llega más rápido: el backend lo consulta cada 5 s y avisa con `eventos-recibidos` (#239).
 */
export const INTERVALO_SINCRONIZACION_MS = 2 * 60 * 1000;

/** Los proyectos del servidor reciben cambios aunque no exista sesión ni workspace de Unity. */
export function useEventosServidor(activo: boolean) {
  const subirVersionDatos = useStore((s) => s.subirVersionDatos);
  const refrescarRamaWorkspace = useStore((s) => s.refrescarRamaWorkspace);
  useEffect(() => {
    if (!activo || !enTauri()) return;
    let cancelado = false;
    let dejar: (() => void) | undefined;
    void api.alEventosRecibidos((resumen) => {
      if (!cancelado && resumen.aplicados > 0) {
        subirVersionDatos();
        void refrescarRamaWorkspace();
      }
    }).then((limpiar) => {
      if (cancelado) limpiar();
      else dejar = limpiar;
    });
    return () => { cancelado = true; dejar?.(); };
  }, [activo, subirVersionDatos, refrescarRamaWorkspace]);
}

/** El chat (#332) y la campana (#334) se leen al entrar al proyecto y cada vez que cambian los datos. */
export function useChatYNotificaciones(activo: boolean) {
  const proyecto = useStore((s) => s.proyectoActual);
  const correo = useStore((s) => s.currentEmail);
  const versionDatos = useStore((s) => s.versionDatos);
  const cargarChat = useStore((s) => s.cargarChat);
  const cargarNotificaciones = useStore((s) => s.cargarNotificaciones);
  useEffect(() => {
    if (!activo) return;
    void cargarChat();
    void cargarNotificaciones();
  }, [activo, proyecto, correo, versionDatos, cargarChat, cargarNotificaciones]);
}

/** Lo que crea o edita una IA por el servidor MCP (#315) aparece sin recargar. */
export function useCambiosMcp(activo: boolean) {
  const subirVersionDatos = useStore((s) => s.subirVersionDatos);
  useEffect(() => {
    if (!activo) return;
    let cancelado = false;
    let dejar: (() => void) | undefined;
    void api.alCambioMcp(subirVersionDatos).then((limpiar) => {
      if (cancelado) limpiar();
      else dejar = limpiar;
    });
    return () => { cancelado = true; dejar?.(); };
  }, [activo, subirVersionDatos]);
}

/**
 * Trae los cambios de las demás máquinas (`sincronizar_eventos`, #92): al entrar al proyecto, al volver
 * a la ventana y cada 2 minutos. Si llegó algo nuevo, sube `versionDatos` en el store: las pantallas
 * que leen del backend lo usan como dependencia para volver a pedir sus datos solas.
 * También escucha el polling de Unity VC (`unity-vc-actualizado`) para mantener al día commits y rama.
 * Un fallo no se muestra cada 2 minutos: se reintenta en la próxima revisión.
 */
export function useSincronizacionEventos(activo: boolean) {
  const subirVersionDatos = useStore((s) => s.subirVersionDatos);
  const aplicarResumenPolling = useStore((s) => s.aplicarResumenPolling);
  const refrescarRamaWorkspace = useStore((s) => s.refrescarRamaWorkspace);
  const mostrarAlertaRamaAjena = useStore((s) => s.mostrarAlertaRamaAjena);

  useEffect(() => {
    if (!activo) return;
    let cancelado = false;
    let dejarUnity: (() => void) | undefined;
    let dejarAlerta: (() => void) | undefined;
    const revisar = async () => {
      void refrescarRamaWorkspace();
      try {
        const resumen = await api.sincronizarEventos();
        if (!cancelado && resumen.aplicados > 0) subirVersionDatos();
      } catch (e) {
        console.warn('No se pudieron traer los cambios del equipo', e);
      }
    };
    const alVolver = () => {
      if (document.visibilityState === 'visible') void revisar();
    };

    if (enTauri()) {
      void api
        .alUnityActualizado((resumen) => {
          if (!cancelado) void aplicarResumenPolling(resumen);
        })
        .then((dejar) => {
          if (cancelado) {
            dejar();
          } else {
            dejarUnity = dejar;
          }
        });
      // Cambios en main, dev o la rama de otra persona en este workspace (#111).
      void api
        .alAlertaRamaAjena((alerta) => {
          if (!cancelado) mostrarAlertaRamaAjena(alerta);
        })
        .then((dejar) => {
          if (cancelado) {
            dejar();
          } else {
            dejarAlerta = dejar;
          }
        });
    }

    void revisar();
    const temporizador = window.setInterval(() => void revisar(), INTERVALO_SINCRONIZACION_MS);
    window.addEventListener('focus', alVolver);
    document.addEventListener('visibilitychange', alVolver);
    return () => {
      cancelado = true;
      dejarUnity?.();
      dejarAlerta?.();
      window.clearInterval(temporizador);
      window.removeEventListener('focus', alVolver);
      document.removeEventListener('visibilitychange', alVolver);
    };
  }, [activo, subirVersionDatos, aplicarResumenPolling, mostrarAlertaRamaAjena, refrescarRamaWorkspace]);
}
