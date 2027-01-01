// Domain model for BranchBoard — shapes derived from documentacion/BACKEND.md.
// This is a UI mockup: everything lives in memory, no persistence.

// Colaborador externo: sube archivos puntuales (imagen, audio, video, animación, .fbx) en subtareas
// simples, con workspace parcial (Gluon); no descarga el proyecto completo ni necesita Unity.
export type Rol = 'Administrador' | 'Líder' | 'Desarrollador' | 'Tester' | 'Colaborador externo';

export const ROLES: Rol[] = ['Administrador', 'Líder', 'Desarrollador', 'Tester', 'Colaborador externo'];

export type TipoTarea =
  | 'Scripting'
  | 'Modelado 3D'
  | 'Modelado 2D'
  | 'Animación'
  | 'Imagen'
  | 'UI/Interfaz'
  | 'Audio'
  | 'Música'
  | 'Video'
  | 'Testing'
  | 'Corrección'
  | 'Ajustes'
  // Solo para la subtarea "En espera" (trabajo sin check-in en la rama de su padre); al llegar el
  // check-in, el bot decide su tipo. No está en
  // TIPOS_TAREA, así que no aparece en Categorías ni se puede elegir al crear una tarea.
  | 'Sin definir';

export const TIPOS_TAREA: TipoTarea[] = [
  'Scripting',
  'Modelado 3D',
  'Modelado 2D',
  'Animación',
  'Imagen',
  'UI/Interfaz',
  'Audio',
  'Música',
  'Video',
  'Testing',
  'Corrección',
  'Ajustes',
];

export type EstadoTarea = 'por hacer' | 'en producción' | 'en revisión' | 'terminada';

export const ESTADOS: EstadoTarea[] = ['por hacer', 'en producción', 'en revisión', 'terminada'];

export interface Usuario {
  email: string;
  nombre: string;
  apellido: string;
  rol: Rol;
  fecha_alta: string;
  // Con el proyecto en el servidor (#241): invitado por correo, todavía sin cuenta. Entra al registrarse
  // con ese correo; mientras tanto no tiene acceso.
  invitado?: boolean;
}

// Una línea de `cm workspace list`: workspace de Unity VC ya clonado en esta máquina.
export interface WorkspaceUnityVC {
  nombre: string;
  repo: string;
  ruta: string;
  tiene_db_branchboard: boolean; // false = proyecto que nunca se configuró con BranchBoard
}

export interface Sprint {
  id: string;
  nombre: string;
  descripcion: string;
  con_fecha: boolean;
  fecha_inicio: string;
  duracion_dias: number | null;
  fecha_fin: string | null;
  cerrado: boolean;
  fecha_cierre_real: string | null;
  creado_por: string;
  // Reporte: copia de sus tareas tal como estaban al cerrarse (solo sprints). El reporte se arma con esta
  // copia, porque al cerrar las tareas sin terminar quedan libres y siguen cambiando.
  reporte?: Tarea[];
}

export interface Tarea {
  id: string;
  titulo: string;
  // Detalles: texto opcional — qué hay que hacer, los pasos, dónde está cada cosa. Vacío si no hay
  // (la interfaz muestra "Sin detalles."). Reemplaza a la antigua "descripción".
  detalles: string;
  tipo: TipoTarea;
  tarea_padre_id: string | null;
  archivo_ruta: string | null;
  estado: EstadoTarea;
  pendiente_aprobacion: boolean;
  rama_asociada: string | null;
  // 'rama' cuando ya se tomó (se creó su rama). Ya no existen tareas de check-in directo: toda
  // tarea se trabaja en su propia rama y los check-ins son guardados dentro de ella.
  modo_trabajo: 'rama' | null;
  modificada: boolean; // badge "hay cambios nuevos"
  creado_por: string;
  // AAAA-MM-DD, se pone sola al crear la tarea con la fecha local del equipo (no se edita).
  fecha_creacion: string;
  asignado_a: string | null;
  lider_revision_asignado: string | null;
  // Sprint que la está trabajando ahora (uno a la vez, opcional).
  sprint_id: string | null;
  // Backlog al que pertenece (cómo se organiza; opcional). Puede estar a la vez en un backlog y en un
  // sprint: el sprint la "ocupa" sin sacarla de su backlog. También puede estar suelta (sin ninguno).
  backlog_id: string | null;
  con_fecha: boolean;
  fecha_limite: string | null;
  fecha_completada: string | null;
  eliminada: boolean;
  justificacion_eliminacion: string | null;
  fecha_eliminacion: string | null;
  motivo_rechazo: string | null;
  reporte_testing_origen_id: string | null;
  // Tarea ya terminada (mergeada a dev) que esta corrige o a la que da seguimiento. Es solo
  // una referencia, no jerarquía: la corrección es una tarea general nueva que sale de dev,
  // con su propio número (no T-101-n), porque la rama de la original ya está cerrada.
  tarea_origen_id: string | null;
  // Veces que volvió de "terminada" a "en revisión" (ver LIMITE_REAPERTURAS en useStore).
  reaperturas?: number;
  // UI-only: edición pendiente (sombra amarilla) — derivada de ediciones_pendientes
  edicion_pendiente: boolean;
  // Tarea roja (#225): la crea BranchBoard al ver check-ins hechos directamente en main o dev desde
  // fuera de la app. Sigue en rojo hasta que un Líder/Administrador traslada esos cambios a su rama.
  cambios_directos?: CambiosDirectos | null;
}

/** Un check-in hecho directamente en `/main` o `/main/dev` (#225). */
export interface ChangesetDirecto {
  changeset: number;
  padre: number | null;
  autor: string;
  /** UTC, como la da Unity VC (`2026-11-12T17:20:04Z`). */
  fecha: string;
  comentario: string | null;
  archivos: string[];
}

/** Datos de una tarea roja (#225). `trasladado_en` vacío = sigue en rojo. */
export interface CambiosDirectos {
  /** `/main` o `/main/dev`. */
  rama: string;
  detectado: string;
  changesets: ChangesetDirecto[];
  rama_traslado: string | null;
  changesets_reversion: number[];
  trasladado_en: string | null;
  trasladado_por: string | null;
}

// Un checkin sobre la rama de una tarea genera un commit — una rama acumula
// varios a lo largo del tiempo (ver documentacion/BACKEND.md, "Mover cambios").
/** Comentario de una tarea; `ia` es la IA que lo escribió por MCP a nombre de `autor`. */
export interface Comentario {
  id: string;
  tarea_id: string;
  autor: string;
  texto: string;
  fecha: string;
  ia: string | null;
}

export interface Commit {
  id: string;
  tarea_id: string;
  hash: string;
  /** Título del check-in (primera línea del comentario en Unity VC). */
  mensaje: string;
  autor: string;
  fecha: string;
  /** Descripción del check-in (resto del comentario). Los check-ins antiguos del mockup no la tienen. */
  descripcion?: string;
  /** Tipo del check-in (Scripting, Modelado 3D…). Los check-ins antiguos del mockup no lo tienen. */
  tipo?: TipoTarea;
}

/**
 * Cambios que una tarea trajo de otra con "Traer cambios" (toda la tarea o un solo commit).
 * Son un préstamo temporal: se usan sin modificarlos y se quitan antes de mandar la tarea a
 * revisión, para que no lleguen al merge (evita conflictos). Queda el registro como historial.
 */
export interface CambioTraido {
  id: string;
  /** Tarea que recibió los cambios. */
  tarea_id: string;
  /** Tarea de donde salieron los cambios. */
  origen_id: string;
  /** Commit puntual; null = todos los cambios de la tarea origen. */
  hash: string | null;
  autor: string;
  fecha: string;
  /** Archivos que llegaron con el préstamo (cm diff del merge). */
  archivos: string[];
  /**
   * Archivos prestados que se modificaron después en esta rama: el backend lo detecta solo, cruzando
   * cada check-in (y los cambios sin check-in) contra `archivos`. Si hay alguno, "se tocaron cambios
   * ajenos" y esas modificaciones se eliminan (el archivo vuelve a como llegó en el préstamo).
   */
  archivos_tocados: string[];
  /** Cuándo se quitaron de la rama; null = todavía están en ella. */
  quitado_en: string | null;
  quitado_por: string | null;
}

export interface EdicionPendiente {
  id: string;
  tarea_id: string;
  campos_nuevos: Record<string, string>;
  campos_anteriores: Record<string, string>;
  motivo: string | null;
  creado_por: string;
  fecha: string;
}

export type TipoNotificacion =
  | 'aprobacion_tarea'
  | 'tarea_rechazada'
  | 'tarea_asignada'
  | 'edicion_pendiente'
  | 'tarea_a_revision'
  | 'tarea_reabierta'
  | 'revision_asignada'
  | 'inactividad'
  | 'accion_bd'
  | 'mover_cambios'
  | 'editada_aprobada'
  | 'advertencia'
  | 'tarea_eliminada'
  | 'mensaje'; // mensaje libre de un compañero (desde su perfil)

export interface Notificacion {
  id: string;
  tipo: TipoNotificacion;
  para: string; // email destinatario
  titulo: string;
  cuerpo: string;
  leida: boolean;
  fecha: string;
  tarea_id: string | null;
  accionable: boolean; // ofrece botón de acción directa
}

// Grupo general del proyecto: siempre existe, se llama como el proyecto y están todos.
export const CHAT_GRUPO = 'grupo';

// Grupo de chat creado por alguien del equipo (además del general).
export interface GrupoChat {
  id: string;
  nombre: string;
  miembros: string[]; // emails, incluye a quien lo creó
  creado_por: string;
  fecha: string;
}

// Mensaje del chat: al grupo del proyecto (para = CHAT_GRUPO) o privado entre dos usuarios.
export interface Mensaje {
  id: string;
  de: string; // email
  para: string; // email (privado), CHAT_GRUPO (general) o el id de un GrupoChat
  texto: string;
  fecha: string; // ISO
  /** Quiénes ya lo leyeron (en el grupo cada persona lo lee por su cuenta). */
  leidoPor: string[];
  /** Correos de las personas mencionadas con @. */
  menciones?: string[];
  /** Mensaje de la misma conversación al que responde. */
  responde_a?: string | null;
}

// Mensaje fijado en su conversación (lo ven todos los que están en ella).
export interface FijadoChat {
  mensaje_id: string;
  por: string;
  fecha: string;
}

export interface ReaccionChat {
  mensaje_id: string;
  usuario: string;
  emoji: string;
}

// Documento del proyecto (apartado con el nombre del proyecto, encima de Tareas).
export interface Documento {
  id: string;
  nombre: string;
  tamano: number; // bytes
  subido_por: string; // email
  fecha: string;
  /** Subido por alguien que no es Líder/Administrador: espera su visto bueno (sale en Pendientes). */
  pendiente: boolean;
  /** Solo en el mockup: URL local del archivo subido en esta sesión, para poder abrirlo. */
  url?: string;
}

export interface Backup {
  id: string;
  fecha: string;
  tamano: string;
  /** Si se guardó al restaurar otra copia: de qué copia se cambió. */
  nota?: string;
}

export interface ProyeccionSprint {
  dia_cierre_x: number;
  fecha_cierre_estimada: string;
  a_tiempo: boolean;
  tiene_avance: boolean;
}

export interface AvanceSprint {
  sprint_id: string;
  nombre: string;
  cerrado: boolean;
  por_empezar: boolean;
  total_tareas: number;
  terminadas: number;
  restantes_actuales: number;
  dias: string[];
  restantes_por_dia: number[];
  proyeccion: ProyeccionSprint | null;
}

export interface RitmoBacklog {
  entraron_4_semanas: number;
  salieron_4_semanas: number;
  entran_por_semana: number;
  salen_por_semana: number;
  creciendo: boolean;
}

export interface AvanceBacklog {
  id: string;
  nombre: string;
  es_general: boolean;
  total_tareas: number;
  terminadas: number;
  restantes_actuales: number;
  terminado: boolean;
  fecha_ultimo_cierre: string | null;
  dias: string[];
  restantes_por_dia: number[];
  ritmo: RitmoBacklog;
  dias_faltan_estimados: number | null;
  fecha_cierre_estimada: string | null;
  /** Todavía no hay nada terminado: la fecha sale de un ritmo típico. */
  estimacion_inicial: boolean;
}
