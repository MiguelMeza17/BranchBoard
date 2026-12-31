import { useEffect, useState } from 'react';
import { useStore } from '../store/useStore';
import { esLiderOAdmin, puedeEliminarProyecto, puedeReportarBd, puedeRestaurarBackup } from '../lib/permisos';
import { PageHeader, EmptyState } from '../components/primitives';
import { Seccion } from '../components/Seccion';
import { ConfirmLock } from '../components/ConfirmLock';
import { Modal } from '../components/Modal';
import { SeccionConectarIA } from '../components/ConectarIA';
import { SeccionNotificaciones } from '../components/Avisos';
import { SeccionApariencia } from '../components/InterruptorTema';
import { SeccionSubirAlServidor } from '../components/SubirProyecto';
import { api, enTauri, mensajeDeError, type InfoActualizacion } from '../lib/api';

export function Ajustes() {
  const user = useStore((s) => s.currentUser());
  // Proyecto sin Unity VC: no hay repositorio que borrar;
  // en su lugar se puede exportar.
  const proyectoLocal = useStore((s) => s.proyectoLocal);
  const sinProyecto = useStore((s) => !s.proyectoActual);

  // Sin proyecto abierto solo va lo que es de la app, no del proyecto.
  if (sinProyecto) {
    return (
      <div>
        <PageHeader title="Ajustes" desc="Los ajustes del proyecto aparecen al abrir uno." />
        <div className="space-y-3">
          <SeccionActualizar abierta />
          <SeccionApariencia />
        </div>
      </div>
    );
  }

  return (
    <div>
      <PageHeader title="Ajustes" desc="Acciones administrativas del proyecto. Cada sección aparece según tu rol." />
      <div className="space-y-3">
        <SeccionActualizar />
        <SeccionApariencia />
        <SeccionNotificaciones />
        <SeccionConectarIA />
        {puedeEliminarProyecto(user.rol) && <SeccionSubirAlServidor />}
        {puedeEliminarProyecto(user.rol) && <SeccionExportarProyecto carpeta={proyectoLocal} />}
        <SeccionBackups />
        <SeccionProyecto admin={puedeEliminarProyecto(user.rol) && !proyectoLocal} />
        {!esLiderOAdmin(user.rol) && (
          <EmptyState icon="candado" title="Sin acciones administrativas" desc={`Con tu rol actual no hay ajustes que gestionar${puedeReportarBd(user.rol) ? ' aparte de reportar problemas de BD' : ''}.`} />
        )}
      </div>
    </div>
  );
}

// Exportar proyecto (solo Administrador, proyectos sin Unity VC): guarda todo el proyecto en un archivo
// `.bbproyecto` que se abre en otro equipo con "Ingresar a un proyecto existente" → "Importar". Sin
// contraseña desde #243.
function SeccionExportarProyecto({ carpeta }: { carpeta: string | null }) {
  const showToast = useStore((s) => s.showToast);
  const [exportando, setExportando] = useState(false);

  const exportar = async () => {
    if (!enTauri()) {
      showToast('En la app de escritorio aquí se elige dónde guardar el archivo .bbproyecto', 'info');
      return;
    }
    setExportando(true);
    try {
      const ruta = await api.exportarProyectoLocal();
      if (ruta) showToast(`Proyecto exportado en ${ruta}`);
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setExportando(false);
    }
  };

  return (
    <Seccion title="Exportar proyecto">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 text-sm">
          <div className="text-muted">{carpeta ? 'Carpeta del proyecto' : 'Respaldo del proyecto'}</div>
          <div className="truncate text-xs text-text">
            {carpeta ?? 'Incluye los datos, documentos e imagen. Necesita conexión al servidor.'}
          </div>
        </div>
        <button className="btn-outline btn-sm" disabled={exportando} onClick={() => void exportar()}>
          {exportando ? 'Exportando…' : 'Exportar .bbproyecto'}
        </button>
      </div>
    </Seccion>
  );
}

// Actualizar versión: visible para todos los roles. La app revisa si hay una versión nueva,
// la descarga y se reinstala encima sin perder datos.
function SeccionActualizar({ abierta }: { abierta?: boolean }) {
  const showToast = useStore((s) => s.showToast);
  const [version, setVersion] = useState('');
  // Lo que ya encontró la revisión automática (al abrir y cada hora) sale sin tener que buscar.
  const encontrada = useStore((s) => s.actualizacion);
  const [buscada, setInfo] = useState<InfoActualizacion | null>(null);
  const info = buscada?.version_nueva ? buscada : (encontrada ?? buscada);
  const [estado, setEstado] = useState<'reposo' | 'buscando' | 'instalando'>('reposo');
  const [porcentaje, setPorcentaje] = useState<number | null>(null);

  useEffect(() => {
    void api.versionActual().then(setVersion);
  }, []);

  const buscar = async () => {
    setEstado('buscando');
    try {
      setInfo(await api.buscarActualizacion());
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    }
    setEstado('reposo');
  };

  const instalar = async () => {
    setEstado('instalando');
    setPorcentaje(null);
    try {
      await api.instalarActualizacion((p) => setPorcentaje(p.total ? Math.round((p.descargado / p.total) * 100) : null));
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
      setEstado('reposo');
    }
  };

  const hayNueva = !!info?.version_nueva;

  return (
    <Seccion abierta={abierta || hayNueva} title="Actualizar versión">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="text-sm">
          <span className="text-muted">Versión instalada</span>
          <span className="ml-2 font-mono text-text">{version}</span>
          {info && !hayNueva && <span className="chip ml-3 border border-primary/40 bg-primary/15 text-primary">Al día</span>}
        </div>
        <button className="btn-outline btn-sm" disabled={estado !== 'reposo'} onClick={buscar}>
          {estado === 'buscando' ? 'Buscando…' : 'Buscar actualizaciones'}
        </button>
      </div>

      {hayNueva && (
        <div className="mt-4 rounded-lg border border-primary/50 bg-primary-soft p-4">
          <div className="text-sm font-semibold text-text">
            Versión nueva <span className="font-mono">{info?.version_nueva}</span>
          </div>
          {info?.notas && <p className="mt-1 whitespace-pre-line text-sm text-muted">{info.notas}</p>}
          {estado === 'instalando' ? (
            <div className="mt-3" role="status" aria-live="polite">
              <div className="h-2 overflow-hidden rounded-full bg-surface-3">
                <div className="h-full bg-primary transition-all" style={{ width: `${porcentaje ?? 5}%` }} />
              </div>
              <div className="mt-1 text-xs text-faint">{porcentaje === null ? 'Descargando…' : `Descargando… ${porcentaje}%`}</div>
            </div>
          ) : (
            <button className="btn-primary btn-sm mt-3" onClick={instalar}>Actualizar y reiniciar</button>
          )}
        </div>
      )}
    </Seccion>
  );
}

function SeccionBackups() {
  const user = useStore((s) => s.currentUser());
  const backups = useStore((s) => s.backups);
  const tamanoActual = useStore((s) => s.tamanoActual);
  const restaurarBackup = useStore((s) => s.restaurarBackup);
  const cargarBackups = useStore((s) => s.cargarBackups);
  const enServidor = useStore((s) => s.backupsEnServidor);
  const reportarProblemaBd = useStore((s) => s.reportarProblemaBd);
  const [ocupado, setOcupado] = useState(false);
  const esAdmin = puedeRestaurarBackup(user.rol);
  useEffect(() => {
    if (esAdmin) void cargarBackups();
  }, [esAdmin, cargarBackups]);
  // La fila "Actual" es la base de datos en uso: siempre arriba y con la fecha de hoy.
  const hoy = new Date().toLocaleDateString('en-CA'); // YYYY-MM-DD en hora local
  const [restaurar, setRestaurar] = useState<string | null>(null);
  const [reportar, setReportar] = useState(false);
  const [motivo, setMotivo] = useState('');
  const enRestaurar = backups.find((b) => b.id === restaurar);

  if (esAdmin) {
    return (
      <Seccion title="Copias de seguridad">
        {enServidor && (
          <p className="mb-3 text-sm text-muted">
            Los datos de este proyecto están en el servidor. Estas copias quedan en tu equipo y no se pueden restaurar desde
            aquí: no cambiarían lo que ve el equipo.
          </p>
        )}
        <div className="space-y-2">
          <div className="flex items-center justify-between rounded-lg border border-primary/50 bg-primary-soft px-3 py-2.5">
            <div className="text-sm">
              <span className="text-text">{hoy}</span>
              <span className="ml-2 text-xs text-faint">{tamanoActual}</span>
            </div>
            <span className="chip border border-primary/40 bg-primary/15 text-primary">Actual</span>
          </div>
          {backups.map((b) => (
            <div key={b.id} className="flex items-center justify-between gap-3 rounded-lg border border-border bg-surface-2 px-3 py-2.5">
              <div className="min-w-0 text-sm">
                <span className="text-text">{b.fecha}</span>
                <span className="ml-2 text-xs text-faint">{b.tamano}</span>
                {b.nota && <div className="text-[11px] text-faint">{b.nota}</div>}
              </div>
              {!enServidor && (
                <button className="btn-outline btn-sm" onClick={() => setRestaurar(b.id)}>Restaurar</button>
              )}
            </div>
          ))}
        </div>
        <ConfirmLock
          open={!!restaurar}
          onClose={() => setRestaurar(null)}
          onConfirm={async () => {
            if (!restaurar || ocupado) return;
            setOcupado(true);
            await restaurarBackup(restaurar);
            setOcupado(false);
            setRestaurar(null);
          }}
          ocupado={ocupado}
          title="Restaurar copia"
          tone="danger"
          palabra="restaurar"
          confirmLabel="Restaurar base de datos"
          description={`La base de datos pasará a ser la de la copia del ${enRestaurar?.fecha ?? ''}. La actual se guarda antes como una copia más, tal cual está, así que puedes volver a ella.`}
        />
      </Seccion>
    );
  }

  // Líder / Desarrollador: reportar problema
  if (!puedeReportarBd(user.rol)) return null;
  return (
    <Seccion title="Base de datos">
      <p className="text-sm text-muted">Solo el Administrador puede restaurar backups. Si detectas un problema, repórtalo.</p>
      <button className="btn-outline btn-sm mt-3" onClick={() => setReportar(true)}>Reportar problema con la base de datos</button>
      <Modal
        open={reportar}
        onClose={() => setReportar(false)}
        title="Reportar problema con la base de datos"
        size="sm"
        footer={
          <>
            <button className="btn-ghost" onClick={() => setReportar(false)}>Cancelar</button>
            <button className="btn-primary" disabled={ocupado || motivo.trim().length < 3} onClick={async () => {
              setOcupado(true);
              const enviado = await reportarProblemaBd(motivo);
              setOcupado(false);
              if (enviado) { setReportar(false); setMotivo(''); }
            }}>Enviar</button>
          </>
        }
      >
        <label className="label">Motivo</label>
        <textarea className="input min-h-[90px] resize-y" value={motivo} onChange={(e) => setMotivo(e.target.value)} placeholder="Describe qué está pasando con la BD…" />
      </Modal>
    </Seccion>
  );
}

// Nombre y eliminación: solo el Administrador, en proyectos con Unity VC. Cerrar el proyecto: todos.
function SeccionProyecto({ admin }: { admin: boolean }) {
  const proyecto = useStore((s) => s.proyectoActual);
  const cerrarProyecto = useStore((s) => s.cerrarProyecto);
  const renombrar = useStore((s) => s.renombrarProyecto);
  const showToast = useStore((s) => s.showToast);
  const [nombre, setNombre] = useState(proyecto);
  useEffect(() => setNombre(proyecto), [proyecto]);
  const [open, setOpen] = useState(false);
  const [ocupado, setOcupado] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const workspaces = useStore((s) => s.workspaces);
  const workspaceActual = useStore((s) => s.workspaceActual);
  const setWorkspaces = useStore((s) => s.setWorkspaces);
  const cambiarDeProyecto = useStore((s) => s.cambiarDeProyecto);
  const cambio = nombre.trim() && nombre.trim() !== proyecto;

  const botonCerrar = (
    <button className="btn-primary" onClick={() => void cerrarProyecto()}>
      Cerrar proyecto
    </button>
  );

  if (!admin) {
    return (
      <Seccion title="Proyecto">
        <p className="text-sm text-muted">
          Sales de {proyecto} y vuelves a la pantalla para elegir otro proyecto. No se borra nada.
        </p>
        <div className="mt-3">{botonCerrar}</div>
      </Seccion>
    );
  }

  return (
    <Seccion title="Proyecto" danger>
      <label className="label">Nombre del proyecto</label>
      <div className="flex flex-wrap gap-2">
        <input className="input max-w-sm" value={nombre} onChange={(e) => setNombre(e.target.value)} />
        <button className="btn-outline btn-sm" disabled={!cambio || ocupado} onClick={async () => { setOcupado(true); await renombrar(nombre); setOcupado(false); }}>
          Guardar
        </button>
      </div>

      <div className="mt-5 rounded-lg border border-danger/40 p-4">
        <div className="text-sm font-semibold text-red-300">Eliminar proyecto</div>
        <p className="mt-1 text-sm text-muted">
          Elimina el repositorio del proyecto en Unity VC. Requiere escribir el nombre exacto del proyecto y tener en Unity Version Control el
          permiso para borrar repositorios (<span className="font-mono">rmrepository</span>).
        </p>
        <p className="mt-2 text-xs text-muted">Las carpetas del equipo y las copias locales no se borran.</p>
        <div className="mt-3 flex flex-wrap gap-2">
          <button className="btn-danger" onClick={() => { setError(null); setOpen(true); }}>Eliminar proyecto permanentemente</button>
          {botonCerrar}
        </div>
      </div>
      <ConfirmLock
        open={open}
        onClose={() => setOpen(false)}
        onConfirm={async (_, confirmacion) => {
          if (ocupado) return;
          setOcupado(true);
          setError(null);
          try {
            const resultado = await api.eliminarProyecto(confirmacion ?? '', () => ({
              repo: workspaces.find((w) => w.nombre === workspaceActual)?.repo ?? '',
              nombre: proyecto,
            }));
            setWorkspaces(workspaces.filter((w) => w.repo !== resultado.repo));
            setOpen(false);
            cambiarDeProyecto();
            showToast(`Proyecto ${resultado.nombre} eliminado de Unity VC`, 'info');
          } catch (e) {
            setError(mensajeDeError(e));
          } finally {
            setOcupado(false);
          }
        }}
        title="Eliminar proyecto permanentemente"
        tone="danger"
        palabra={proyecto}
        exacta
        ocupado={ocupado}
        error={error}
        confirmLabel="Eliminar proyecto"
        description={<>Escribe el nombre exacto del proyecto <strong className="font-mono text-text">{proyecto}</strong> para confirmar. Esta es la acción más destructiva de la app.</>}
      />
    </Seccion>
  );
}
