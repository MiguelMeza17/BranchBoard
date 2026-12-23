import { useEffect, useState } from 'react';
import { api, mensajeDeError, type SolicitudAcceso } from '../lib/api';
import { useStore } from '../store/useStore';
import { useSolicitudes } from '../store/useSolicitudes';
import { Modal } from './Modal';

/**
 * Se abrió un proyecto que ya usa BranchBoard sin estar en su equipo: en vez de un error, se le pide
 * acceso a sus Líderes y Administradores, que lo aprueban y eligen el rol en Usuarios.
 */
export function ModalSolicitarAcceso() {
  const pedir = useSolicitudes((s) => s.pedir);
  const setPedir = useSolicitudes((s) => s.setPedir);
  const showToast = useStore((s) => s.showToast);
  const [mensaje, setMensaje] = useState('');
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setMensaje('');
    setError(null);
  }, [pedir?.org, pedir?.repo]);
  if (!pedir) return null;

  const cerrar = () => setPedir(null);
  const hacer = async (operacion: () => Promise<void>, pendiente: boolean, aviso: string) => {
    setOcupado(true);
    setError(null);
    try {
      await operacion();
      // Si cerró la ventana mientras se enviaba, no se vuelve a abrir.
      if (useSolicitudes.getState().pedir === pedir) setPedir({ ...pedir, pendiente });
      showToast(aviso);
    } catch (e) {
      setError(mensajeDeError(e));
    } finally {
      setOcupado(false);
    }
  };

  return (
    <Modal
      open
      onClose={cerrar}
      size="sm"
      title={pedir.pendiente ? 'Solicitud enviada' : `Solicitar acceso a ${pedir.proyecto}`}
      footer={
        pedir.pendiente ? (
          <>
            <button
              type="button"
              className="btn-ghost btn-sm"
              disabled={ocupado}
              onClick={() => void hacer(() => api.retirarSolicitudAcceso(pedir.org, pedir.repo), false, 'Solicitud retirada')}
            >
              Retirar solicitud
            </button>
            <button type="button" className="btn-primary btn-sm" onClick={cerrar}>
              Entendido
            </button>
          </>
        ) : (
          <>
            <button type="button" className="btn-ghost btn-sm" onClick={cerrar}>
              Cancelar
            </button>
            <button
              type="button"
              className="btn-primary btn-sm"
              disabled={ocupado}
              onClick={() => void hacer(() => api.solicitarAcceso(pedir.org, pedir.repo, mensaje), true, 'Solicitud enviada')}
            >
              {ocupado ? 'Enviando…' : 'Solicitar acceso'}
            </button>
          </>
        )
      }
    >
      {pedir.pendiente ? (
        <p className="text-sm text-muted">
          Un Líder o Administrador de <span className="font-semibold text-text">{pedir.proyecto}</span> tiene que
          aprobarla y darte un rol. Cuando lo haga, abre el proyecto otra vez y entrarás directo.
        </p>
      ) : (
        <div className="space-y-3">
          <p className="text-sm text-muted">
            Todavía no estás en el equipo de este proyecto en BranchBoard. Tu solicitud les llega a sus Líderes y
            Administradores con tu correo (<span className="font-mono text-xs text-text">{pedir.email}</span>).
          </p>
          <div>
            <label className="label" htmlFor="mensaje-solicitud">Mensaje (opcional)</label>
            <textarea
              id="mensaje-solicitud"
              className="input min-h-[72px]"
              maxLength={500}
              value={mensaje}
              disabled={ocupado}
              onChange={(e) => setMensaje(e.target.value)}
            />
          </div>
        </div>
      )}
      {error && <p role="alert" className="mt-3 text-sm text-red-300">{error}</p>}
    </Modal>
  );
}

/** Cada cuánto se revisa si alguien pidió acceso. */
const INTERVALO_MS = 30_000;

const CLAVE_AVISADAS = 'branchboard.solicitudesAvisadas.v1';

/**
 * Las solicitudes de las que todavía no se avisó en este equipo, y las deja marcadas: el aviso sale una
 * sola vez por solicitud, aunque se cierre la app o se vuelva a abrir el proyecto. La campana y el número
 * de Usuarios siguen hasta que alguien la responde.
 */
function sinAvisar(lista: SolicitudAcceso[]): SolicitudAcceso[] {
  if (lista.length === 0) return [];
  const correo = useStore.getState().currentEmail;
  const clave = (s: SolicitudAcceso) => `${correo}|${s.usuario_id}|${s.solicitado_en}`;
  let avisadas: string[] = [];
  try {
    const guardadas: unknown = JSON.parse(localStorage.getItem(CLAVE_AVISADAS) ?? '[]');
    if (Array.isArray(guardadas)) avisadas = guardadas.filter((x): x is string => typeof x === 'string');
  } catch {
    // dato dañado: se empieza de nuevo
  }
  const nuevas = lista.filter((s) => !avisadas.includes(clave(s)));
  if (nuevas.length > 0) {
    try {
      localStorage.setItem(CLAVE_AVISADAS, JSON.stringify([...avisadas, ...nuevas.map(clave)].slice(-200)));
    } catch {
      // sin almacenamiento: puede avisar otra vez al reabrir
    }
  }
  return nuevas;
}

/** Mantiene al día las solicitudes del proyecto abierto y avisa cuando llega una nueva. */
export function useRevisarSolicitudes() {
  const proyecto = useStore((s) => s.proyectoActual);
  const revision = useStore((s) => s.revisionEquipo);
  const rol = useStore((s) => s.currentUser().rol);
  useEffect(() => {
    const { cargar, limpiar } = useSolicitudes.getState();
    limpiar();
    if (!proyecto) return;
    const revisar = async () => {
      await cargar();
      const nuevas = sinAvisar(useSolicitudes.getState().lista);
      if (nuevas.length > 0) {
        useStore.getState().showToast(
          nuevas.length === 1 ? `${nuevas[0].correo} pide acceso al proyecto` : `${nuevas.length} personas piden acceso al proyecto`,
          'info'
        );
      }
    };
    void revisar();
    const timer = window.setInterval(() => void revisar(), INTERVALO_MS);
    return () => window.clearInterval(timer);
  }, [proyecto, revision, rol]);
}
