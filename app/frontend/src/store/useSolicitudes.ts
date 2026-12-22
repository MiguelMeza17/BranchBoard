import { create } from 'zustand';
import { api, mensajeDeError, type EntradaProyecto, type SolicitudAcceso } from '../lib/api';
import { esLiderOAdmin } from '../lib/permisos';
import type { Rol } from '../types';
import { useStore } from './useStore';

export type EntradaSolicitar = Extract<EntradaProyecto, { estado: 'solicitar_acceso' }>;

/** Proyecto y cuenta de una lectura: si cambian mientras responde el servidor, la respuesta se descarta. */
const contexto = () => {
  const s = useStore.getState();
  return `${s.revisionEquipo}\n${s.proyectoActual}\n${s.currentEmail}`;
};

/**
 * Solicitudes de acceso: la propia (`pedir`, cuando se abre un proyecto sin estar en su equipo) y las que
 * esperan respuesta en el proyecto abierto (`lista`, solo Líderes y Administradores).
 */
export const useSolicitudes = create<{
  pedir: EntradaSolicitar | null;
  setPedir: (e: EntradaSolicitar | null) => void;
  lista: SolicitudAcceso[];
  /** Id de la solicitud que se está respondiendo. */
  ocupada: string | null;
  limpiar: () => void;
  cargar: () => Promise<void>;
  aprobar: (s: SolicitudAcceso, rol: Rol) => Promise<void>;
  rechazar: (s: SolicitudAcceso) => Promise<void>;
}>((set, get) => {
  const responder = async (s: SolicitudAcceso, operacion: () => Promise<void>, mensaje: string) => {
    if (get().ocupada) return;
    const antes = contexto();
    set({ ocupada: s.usuario_id });
    try {
      await operacion();
      if (contexto() !== antes) return;
      set((e) => ({ lista: e.lista.filter((x) => x.usuario_id !== s.usuario_id) }));
      useStore.getState().showToast(mensaje);
      void useStore.getState().cargarUsuarios();
    } catch (e) {
      useStore.getState().showToast(mensajeDeError(e), 'danger');
      // Otra persona pudo responderla antes: la lista se pone al día.
      void get().cargar();
    } finally {
      set({ ocupada: null });
    }
  };
  return {
    pedir: null,
    setPedir: (pedir) => set({ pedir }),
    lista: [],
    ocupada: null,
    limpiar: () => set({ lista: [] }),
    cargar: async () => {
      const st = useStore.getState();
      if (!st.proyectoActual || !esLiderOAdmin(st.currentUser().rol)) return set({ lista: [] });
      const antes = contexto();
      try {
        const lista = await api.listarSolicitudesAcceso();
        // Una respuesta que salió antes de aprobar o rechazar no puede devolver esa solicitud a la lista.
        if (contexto() === antes && !get().ocupada) set({ lista });
      } catch (e) {
        // Sin internet se reintenta en la próxima revisión.
        console.warn('No se pudieron leer las solicitudes de acceso', e);
      }
    },
    aprobar: (s, rol) =>
      responder(s, () => api.aprobarSolicitudAcceso(s.usuario_id, rol), `${s.correo} ya está en el proyecto como ${rol}`),
    rechazar: (s) =>
      responder(s, () => api.rechazarSolicitudAcceso(s.usuario_id), `Solicitud de ${s.correo} rechazada`),
  };
});
