import { useEffect, useState } from 'react';
import { Modal } from './Modal';
import { CrearSubtareaSeccion } from './CrearSubtarea';
import { CrearTareaModal } from './CrearTareaModal';
import { MoverTareaModal, MoverTareaSeccion } from './MoverTarea';
import { AccionesRama, CambiosTraidos, RamaDeLaTarea } from './AccionesRama';
import { CambiosEntrantes, CheckinsDeLaRama, PendingChanges } from './CheckinsDeLaRama';
import { CambiosGuardadosSeccion } from './CambiosGuardados';
import { ComentariosTarea } from './ComentariosTarea';
import { CambiosDirectosSeccion } from './CambiosDirectos';
import { AsignarRecurso, DescartarBorradores } from './AsignarRecurso';
import { clasesDeTarea, type Borrador } from '../lib/recursos';
import { estadoMeta } from '../lib/ui';
import { useStore } from '../store/useStore';
import type { Tarea } from '../types';

// Ventana de detalles de una tarea: la misma en el Tablero Scrum, el tablero de categoría y la Lista
// de tareas. Arriba su rama y las secciones de la rama; al pie, los botones de la rama
// (Abrir en Unity, Traer cambios, Editar).
export function DetalleTareaModal({ tarea: abierta, onClose }: { tarea: Tarea | null; onClose: () => void }) {
  // Quien la abre pasa la tarea de ese momento: se muestra la del store para ver los cambios mientras está
  // abierta (ej. "Trasladar a una rama" de una tarea roja, #225).
  const tarea = useStore((s) => (abierta ? s.tareas.find((t) => t.id === abierta.id) : undefined)) ?? abierta;
  const crearTareaConSubtareas = useStore((s) => s.crearTareaConSubtareas);
  const rol = useStore((s) => s.currentUser().rol);
  const sprints = useStore((s) => s.sprints);
  const [creando, setCreando] = useState(false);
  const [moviendo, setMoviendo] = useState(false);
  // Archivos elegidos que aún no se guardan: viven aquí para no perderse al crear una subtarea o mover la tarea.
  const [borradores, setBorradores] = useState<Borrador[]>([]);
  const [avisando, setAvisando] = useState(false);
  const cerrar = () => (borradores.length ? setAvisando(true) : onClose());
  useEffect(() => {
    setBorradores([]);
    setAvisando(false);
    setCreando(false);
    setMoviendo(false);
  }, [abierta?.id]);
  return (
    <>
    {/* Mientras se crea una subtarea o se mueve la tarea, los detalles se ocultan; al terminar o cerrar, vuelven. */}
    <Modal
      open={!!tarea && !creando && !moviendo}
      onClose={cerrar}
      title={tarea?.titulo ?? ''}
      subtitle={tarea ? `${tarea.id} · ${tarea.tipo}` : ''}
      size="xl"
      footer={tarea ? <AccionesRama tarea={tarea} onCerrar={cerrar} /> : undefined}
    >
      {tarea && (
        // Dos columnas (la rama a la izquierda, los datos a la derecha) para que quepa sin desplazarse.
        <div className="grid items-start gap-4 text-sm md:grid-cols-2">
          <div className="min-w-0 space-y-4">
            <CambiosDirectosSeccion tarea={tarea} />
            <RamaDeLaTarea tarea={tarea} />
            {clasesDeTarea(tarea.tipo).length > 0 && <AsignarRecurso key={tarea.id} tarea={tarea} borradores={borradores} setBorradores={setBorradores} />}
            <PendingChanges tarea={tarea} />
            <CambiosGuardadosSeccion tarea={tarea} />
            <CambiosEntrantes tarea={tarea} />
            <CheckinsDeLaRama tarea={tarea} />
            <CambiosTraidos tarea={tarea} />
          </div>
          <div className="min-w-0 space-y-4">
            <div className="rounded-xl border border-border bg-surface p-3">
              <dt className="mb-2 text-xs font-semibold text-muted">Detalles</dt>
              {tarea.detalles ? (
                <p className="whitespace-pre-wrap break-words rounded-lg border border-border bg-surface-2 px-3 py-2 leading-relaxed text-text">
                  {tarea.detalles}
                </p>
              ) : (
                <p className="text-faint">Sin detalles.</p>
              )}
            </div>
            <dl className="grid grid-cols-2 gap-3 border-t border-border pt-3 [&>div]:min-w-0">
              {/* La ruta de una rama puede ser larga (ramas hechas en Plastic): ocupa toda la fila y, si
                  aun así no cabe, se corta pareja en vez de dejar un pedazo suelto en otra línea. */}
              <div className="col-span-2 min-w-0">
                <dt className="text-xs text-faint">Rama</dt>
                <dd className="break-all font-mono text-accent">{tarea.rama_asociada ?? '— sin rama —'}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Estado</dt>
                <dd className="text-text">{estadoMeta[tarea.estado].label}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Asignado a</dt>
                <dd className="break-words text-text">{tarea.asignado_a ?? 'Sin asignar'}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Creado por</dt>
                <dd className="break-words text-text">{tarea.creado_por}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Fecha de creación</dt>
                <dd className="text-text">{tarea.fecha_creacion}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Fecha límite</dt>
                <dd className="text-text">{tarea.fecha_limite ?? 'Sin fecha'}</dd>
              </div>
              <div>
                <dt className="text-xs text-faint">Pendiente aprobación</dt>
                <dd className="text-text">{tarea.pendiente_aprobacion ? 'Sí' : 'No'}</dd>
              </div>
            </dl>
            <ComentariosTarea tarea={tarea} />
            <CrearSubtareaSeccion tarea={tarea} onCrear={() => setCreando(true)} />
            <MoverTareaSeccion tarea={tarea} onMover={() => setMoviendo(true)} />
          </div>
        </div>
      )}
    </Modal>
    {avisando && (
      <DescartarBorradores
        borradores={borradores}
        onSeguir={() => setAvisando(false)}
        onDescartar={() => {
          setBorradores([]);
          setAvisando(false);
          onClose();
        }}
      />
    )}
    {tarea && moviendo && <MoverTareaModal tarea={tarea} onClose={() => setMoviendo(false)} />}
    {tarea && creando && (
      <CrearTareaModal
        tareaPadre={tarea}
        modoForzado="especifica"
        rolUsuario={rol}
        sprints={sprints}
        onClose={() => setCreando(false)}
        onCreate={(data) => {
          crearTareaConSubtareas({ ...data, tarea_padre_id: tarea.id });
          setCreando(false);
        }}
      />
    )}
    </>
  );
}
