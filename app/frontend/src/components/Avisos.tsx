import { useEffect, useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useStore } from '../store/useStore';
import { api, enTauri, mensajeDeError, type EstadoAvisos, type PreferenciasAvisos } from '../lib/api';
import { rutaDeAviso } from '../lib/avisos';
import { Modal } from './Modal';
import { Seccion } from './Seccion';

function Interruptor({
  titulo,
  detalle,
  activo,
  bloqueado,
  onCambio,
}: {
  titulo: string;
  detalle?: string;
  activo: boolean;
  bloqueado?: boolean;
  onCambio: (valor: boolean) => void;
}) {
  return (
    <label className={`flex items-center justify-between gap-4 py-2 ${bloqueado ? 'opacity-50' : 'cursor-pointer'}`}>
      <span className="min-w-0">
        <span className="block text-sm text-text">{titulo}</span>
        {detalle && <span className="block text-xs text-faint">{detalle}</span>}
      </span>
      <input
        type="checkbox"
        role="switch"
        className="peer sr-only"
        checked={activo}
        disabled={bloqueado}
        onChange={(e) => onCambio(e.target.checked)}
      />
      <span
        aria-hidden="true"
        className="relative h-5 w-9 shrink-0 rounded-full bg-border-strong transition after:absolute after:left-0.5 after:top-0.5 after:h-4 after:w-4 after:rounded-full after:bg-white after:transition peer-checked:bg-primary peer-checked:after:translate-x-4 peer-focus-visible:ring-2 peer-focus-visible:ring-primary"
      />
    </label>
  );
}

/** Ajustes → Notificaciones (#334): avisos de Windows de este equipo. */
export function SeccionNotificaciones() {
  const showToast = useStore((s) => s.showToast);
  const rol = useStore((s) => s.currentUser().rol);
  const proyecto = useStore((s) => s.proyectoActual);
  const [estado, setEstado] = useState<EstadoAvisos | null>(null);
  const [ocupado, setOcupado] = useState(false);

  useEffect(() => {
    void api.estadoAvisos().then(setEstado).catch((e) => showToast(mensajeDeError(e), 'danger'));
  }, [showToast, rol, proyecto]);

  if (!estado) return null;
  const p = estado.preferencias;
  const guardar = async (cambio: Partial<PreferenciasAvisos>) => {
    setOcupado(true);
    try {
      setEstado(await api.guardarAvisos({ ...p, preguntado: true, ...cambio }));
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setOcupado(false);
    }
  };
  const ids = estado.categorias.map((c) => c.id);
  const todas = p.activos && !ids.some((id) => p.apagadas.includes(id));
  const alternar = (id: string, valor: boolean) =>
    guardar({ apagadas: valor ? p.apagadas.filter((x) => x !== id) : [...p.apagadas, id] });
  const probar = async () => {
    try {
      await api.probarAviso();
      showToast(enTauri() ? 'Aviso enviado. Si no lo ves, revisa que Windows no esté en "No molestar"' : 'Los avisos solo salen en la app de escritorio', 'info');
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    }
  };
  const titulo = 'mb-1 mt-4 text-[11px] font-semibold uppercase tracking-wide text-faint';

  return (
    <Seccion title="Notificaciones">
      <Interruptor
        titulo="Avisos de Windows"
        detalle="Del proyecto que tengas abierto, en este equipo"
        activo={p.activos}
        bloqueado={ocupado}
        onCambio={(activos) => void guardar({ activos })}
      />
      {p.activos && (
        <>
          <h3 className={titulo}>Qué quieres recibir</h3>
          <Interruptor
            titulo="Todas"
            activo={todas}
            bloqueado={ocupado}
            onCambio={(valor) => void guardar({ apagadas: valor ? [] : ids })}
          />
          <div className="divide-y divide-border/60 border-t border-border/60">
            {estado.categorias.map((c) => (
              <Interruptor
                key={c.id}
                titulo={c.titulo}
                detalle={c.detalle}
                activo={!p.apagadas.includes(c.id)}
                bloqueado={ocupado}
                onCambio={(valor) => void alternar(c.id, valor)}
              />
            ))}
          </div>

          <h3 className={titulo}>Cuándo</h3>
          <Interruptor
            titulo="Seguir avisando al cerrar la ventana"
            detalle="BranchBoard queda junto al reloj. Para apagarlo del todo: clic derecho en su ícono y Salir"
            activo={p.segundo_plano}
            bloqueado={ocupado}
            onCambio={(segundo_plano) => void guardar({ segundo_plano })}
          />
          <Interruptor
            titulo="Abrir con Windows"
            detalle="Empieza a escuchar al encender el equipo, sin mostrar la ventana"
            activo={p.abrir_con_windows}
            bloqueado={ocupado || !p.segundo_plano}
            onCambio={(abrir_con_windows) => void guardar({ abrir_con_windows })}
          />
          <Interruptor
            titulo="Horario de descanso"
            detalle="Lo que llegue en esas horas sale junto al terminar"
            activo={p.descanso}
            bloqueado={ocupado}
            onCambio={(descanso) => void guardar({ descanso })}
          />
          {p.descanso && (
            <div className="flex flex-wrap items-center gap-2 pb-2 text-sm text-muted">
              De
              <input
                type="time"
                aria-label="Inicio del descanso"
                className="input h-9 w-auto"
                value={p.descanso_desde}
                onChange={(e) => e.target.value && void guardar({ descanso_desde: e.target.value })}
              />
              a
              <input
                type="time"
                aria-label="Fin del descanso"
                className="input h-9 w-auto"
                value={p.descanso_hasta}
                onChange={(e) => e.target.value && void guardar({ descanso_hasta: e.target.value })}
              />
            </div>
          )}
          <Interruptor
            titulo="Ocultar el texto de los mensajes"
            detalle='Solo dice quién escribió, por ejemplo "Ana te escribió"'
            activo={p.ocultar_texto}
            bloqueado={ocupado}
            onCambio={(ocultar_texto) => void guardar({ ocultar_texto })}
          />
          <button className="btn-outline btn-sm mt-3" onClick={() => void probar()}>
            Probar notificación
          </button>
        </>
      )}
    </Seccion>
  );
}

/** Pide permiso una sola vez, al estar dentro de un proyecto. */
export function PermisoAvisos() {
  const showToast = useStore((s) => s.showToast);
  const dentro = useStore((s) => s.accesoCompletado && !!s.proyectoActual);
  const [preferencias, setPreferencias] = useState<PreferenciasAvisos | null>(null);
  const [cerrada, setCerrada] = useState(true);
  const [ocupado, setOcupado] = useState(false);

  useEffect(() => {
    if (!enTauri() || !dentro) return;
    void api
      .estadoAvisos()
      .then(({ preferencias: p }) => {
        if (!p.preguntado) setPreferencias(p);
      })
      .catch(() => undefined);
  }, [dentro]);

  if (!preferencias) return null;
  const responder = async (activos: boolean) => {
    setOcupado(true);
    try {
      await api.guardarAvisos({ ...preferencias, preguntado: true, activos, segundo_plano: activos && cerrada });
      if (activos) showToast('Avisos encendidos. Los cambias en Ajustes, Notificaciones');
      setPreferencias(null);
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setOcupado(false);
    }
  };
  return (
    <Modal
      open
      onClose={() => void responder(false)}
      size="sm"
      title="¿Quieres recibir avisos?"
      footer={
        <div className="flex w-full justify-end gap-2">
          <button className="btn-ghost btn-sm" disabled={ocupado} onClick={() => void responder(false)}>
            Ahora no
          </button>
          <button className="btn-primary btn-sm" disabled={ocupado} onClick={() => void responder(true)}>
            Activar avisos
          </button>
        </div>
      }
    >
      <p className="text-sm text-muted">
        Windows te avisará cuando te asignen una tarea, te escriban o haya algo por revisar. En Ajustes eliges cuáles.
      </p>
      <label className="mt-4 flex cursor-pointer items-start gap-2 text-sm text-text">
        <input type="checkbox" className="mt-0.5" checked={cerrada} onChange={(e) => setCerrada(e.target.checked)} />
        <span>
          También con la ventana cerrada
          <span className="block text-xs text-faint">BranchBoard queda junto al reloj, escuchando.</span>
        </span>
      </label>
    </Modal>
  );
}

/** Lleva a la pantalla del aviso en el que se hizo clic, cuando ya hay un proyecto abierto. */
export function IrAlAviso() {
  const navigate = useNavigate();
  const listo = useStore((s) => s.accesoCompletado && !!s.proyectoActual && s.tareasCargadas);
  useEffect(() => {
    if (!enTauri() || !listo) return;
    let cancelado = false;
    let dejar: (() => void) | undefined;
    const ir = async () => {
      const ruta = rutaDeAviso(await api.tomarDestinoAviso(), useStore.getState().tareas);
      // Aunque el efecto ya se haya limpiado: el destino se entrega una sola vez y se perdería.
      if (ruta) navigate(ruta.a, { state: ruta.state });
    };
    void ir();
    void api.alAbrirAviso(() => void ir()).then((f) => {
      if (cancelado) f();
      else dejar = f;
    });
    return () => {
      cancelado = true;
      dejar?.();
    };
  }, [listo, navigate]);
  return null;
}
