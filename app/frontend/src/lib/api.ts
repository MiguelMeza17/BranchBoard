// Cliente único del backend. Toda llamada a un comando de Tauri pasa por aquí.
//
// - Dentro de la app de escritorio (Tauri): llama al comando real con `invoke`.
// - En el navegador (`npm run dev`, mockup): no hay backend, así que cada función
//   responde con su versión de mockup (datos en memoria).
//
// Para agregar un comando: una función tipada en `api` que use `llamar`, con el
// nombre del comando de Rust, sus argumentos y qué responde en el mockup.
import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getVersion } from '@tauri-apps/api/app';
import { diffEjemplo, type ArchivoDiff, type Diferencias } from './diff';
import * as ejemplo from './recursosEjemplo';
import type { ArchivoRevisado, Asignacion, Clase, DatosAsignacion, ElementoAssets, ListaAssets, Onda, TextoScript } from './recursos';
import type { Cuenta } from './cuentas';
import type { DestinoProyecto } from './ultimoProyecto';
import type {
  Backup,
  AvanceBacklog,
  AvanceSprint,
  CambioTraido,
  Comentario,
  Commit,
  Documento,
  EdicionPendiente,
  EstadoTarea,
  FijadoChat,
  GrupoChat,
  Mensaje,
  ReaccionChat,
  Notificacion,
  Rol,
  Sprint,
  Tarea,
  Usuario,
  TipoTarea,
  /** Mismos tipos del frontend (`WorkspaceUnityVC`, #125). */
  WorkspaceUnityVC,
} from '../types';

/** Fragmento local de Editor.log; no se guarda ni se envía al servidor. */
export interface LogsUnity {
  archivo: string | null;
  modificado: string | null;
  contenido: string;
  recortado: boolean;
  aviso: string | null;
}

/** Servidor MCP de este equipo (#315). `clave` solo llega con el servidor encendido. */
export interface EstadoMcp {
  activo: boolean;
  url: string;
  solo_lectura: boolean;
  clave: string | null;
}

/** En el navegador no hay servidor: solo se simula el interruptor. */
let mcpMockup: EstadoMcp = { activo: false, url: 'http://127.0.0.1:47315/mcp', solo_lectura: false, clave: null };
const comentariosMockup: Comentario[] = [];

/** Un changeset de la rama que el workspace todavía no tiene (#110). */
export interface ChangesetEntrante {
  changeset: number;
  autor: string;
  fecha: string;
  comentario: string;
  /** Rama de la que vino, si es el merge de otra rama. */
  rama_origen: string | null;
  /** Subtarea dueña de `rama_origen`, si BranchBoard la reconoce. */
  tarea_origen: string | null;
}

/** Cambios entrantes de una rama vistos desde el workspace de esta máquina (#110). */
export interface CambiosEntrantes {
  rama: string;
  rama_actual: string;
  en_rama: boolean;
  changeset_workspace: number | null;
  cabeza: number | null;
  changesets: ChangesetEntrante[];
}

export const enTauri = (): boolean => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const EVENTO_SESION_CADUCADA = 'sesion-unity-vc-caducada';
export const EVENTO_BANDEJA_SALIDA = 'bandeja-salida';

/** Estado de la bandeja de salida hacia el servidor después de cada intento de subida (#238). */
export interface EstadoBandeja {
  pendientes: number;
  subidos: number;
  /** Cambios que el servidor rechazó (p. ej. sin permiso por el rol) y quedaron apartados. */
  rechazados: number;
  /** Por qué quedaron pendientes (sin internet, sin sesión…). */
  error: string | null;
  /** El proyecto de Supabase está pausado (plan gratis, una semana sin uso; #246). */
  servidor_pausado: boolean;
}

/** Avisos de Windows de este equipo (#334). `categorias`: solo las que el rol puede recibir. */
export interface PreferenciasAvisos {
  preguntado: boolean;
  activos: boolean;
  apagadas: string[];
  segundo_plano: boolean;
  abrir_con_windows: boolean;
  ocultar_texto: boolean;
  descanso: boolean;
  /** `HH:MM`. */
  descanso_desde: string;
  descanso_hasta: string;
}
export interface EstadoAvisos {
  preferencias: PreferenciasAvisos;
  categorias: { id: string; titulo: string; detalle: string }[];
}
/** Datos de ejemplo: fuera de la app de escritorio no hay avisos de Windows. */
let avisosDeEjemplo: EstadoAvisos = {
  preferencias: {
    preguntado: true,
    activos: true,
    apagadas: [],
    segundo_plano: true,
    abrir_con_windows: false,
    ocultar_texto: false,
    descanso: false,
    descanso_desde: '22:00',
    descanso_hasta: '07:00',
  },
  categorias: [
    { id: 'asignada', titulo: 'Me asignaron algo', detalle: 'Una tarea o una revisión a tu nombre' },
    { id: 'chat', titulo: 'Me escribieron en el chat', detalle: 'Grupos y privados que no tengas silenciados' },
    { id: 'semanal', titulo: 'Resumen de la semana', detalle: 'Los lunes, cómo avanzó el proyecto' },
  ],
};

/** Lista de Usuarios: solo Líder/Administrador reciben correos ajenos. */
export interface UsuarioVisible extends Omit<Usuario, 'email'> {
  email: string | null;
  propio: boolean;
}

/** Cambios sin enviar de una tarea, guardados aparte para seguir después. No están en su rama. */
export interface CambiosGuardados {
  shelve: number;
  tarea_id: string;
  fecha: string;
  archivos: string[];
}

/** Códigos de error del backend (`app/backend/src/error.rs`). */
export type CodigoError =
  | 'sin_permiso'
  | 'no_encontrado'
  | 'validacion'
  | 'cambios_sin_enviar'
  | 'cm_no_instalado'
  | 'sin_sesion_unity_vc'
  | 'sesion_unity_vc_caducada'
  | 'cm'
  | 'servidor_unity_vc'
  | 'token_servidor_invalido'
  | 'sin_sesion_servidor'
  | 'servidor_sin_conexion'
  | 'servidor_pausado'
  | 'servidor'
  | 'base_datos'
  | 'archivos'
  | 'actualizacion'
  | 'interno';

/** Error que devuelve un comando del backend: `{ codigo, mensaje }`. */
export class ErrorBackend extends Error {
  constructor(
    public readonly codigo: CodigoError,
    public readonly mensaje: string
  ) {
    super(mensaje);
    this.name = 'ErrorBackend';
  }
}

function aErrorBackend(e: unknown): ErrorBackend {
  if (e instanceof ErrorBackend) return e;
  if (e && typeof e === 'object' && 'codigo' in e && 'mensaje' in e) {
    const { codigo, mensaje } = e as { codigo: CodigoError; mensaje: string };
    return new ErrorBackend(codigo, mensaje);
  }
  return new ErrorBackend('interno', typeof e === 'string' ? e : String(e));
}

/** Texto para mostrarle a la persona a partir de cualquier error. */
export const mensajeDeError = (e: unknown): string => aErrorBackend(e).mensaje;

/**
 * Llama a un comando del backend. Fuera de Tauri usa `mockup`.
 * Los errores siempre salen como `ErrorBackend`.
 */
export async function llamar<T>(
  comando: string,
  args: Record<string, unknown> | undefined,
  mockup: () => T | Promise<T>
): Promise<T> {
  try {
    return enTauri() ? await invoke<T>(comando, args) : await mockup();
  } catch (e) {
    const error = aErrorBackend(e);
    if (enTauri() && error.codigo === 'sesion_unity_vc_caducada') {
      window.dispatchEvent(new Event(EVENTO_SESION_CADUCADA));
    }
    throw error;
  }
}

// ───────── Tipos de los comandos ─────────

export interface InfoActualizacion {
  version_actual: string;
  /** `null` si la app ya está al día. */
  version_nueva: string | null;
  notas: string | null;
}

export interface ProgresoActualizacion {
  descargado: number;
  total: number | null;
}

/** Versión que muestra el mockup en el navegador. */
const VERSION_MOCKUP = '0.4.0';

/** Resultado de un escaneo de `ops/` (`sincronizar_eventos`). */
export interface ResumenSincronizacion {
  aplicados: number;
  descartados: number;
  /** Escritos por una versión más nueva de la app: quedan pendientes hasta actualizar. */
  desconocidos: number;
  /** Archivos que todavía no se pueden leer (ej. a medio sincronizar): se reintentan. */
  ilegibles: number;
}

/** Alerta en pantalla cuando hay cambios en `main`, `dev` o una rama ajena (#111). */
export interface AlertaRamaAjena {
  rama_actual: string;
  tarea_ajena_id: string | null;
  dueno_rama: string | null;
  rama_sugerida: string | null;
  tarea_sugerida_id: string | null;
  archivos: string[];
  mensaje: string;
}

/** Resumen de cambios detectados por el polling de Unity VC (#104, #106, #109, #111). */
export interface ResumenPolling {
  rama_actual: string | null;
  tareas_modificadas: string[];
  tareas_cerradas: string[];
  espera_creada?: string | null;
  espera_quitada?: string | null;
  tocados_detectados?: string[];
  alerta_rama_ajena?: AlertaRamaAjena | null;
  sprints_actualizados?: string[];
  inactividad_notificada?: string[];
  /** Tareas rojas creadas o con check-ins directos nuevos en `/main` o `/main/dev` (#225). */
  cambios_directos?: string[];
  /** Tareas creadas desde ramas hijas de dev hechas fuera de BranchBoard (#283). */
  ramas_importadas?: string[];
}

export interface ArchivoPendiente {
  ruta: string;
  estado: string;
  ruta_anterior?: string | null;
}

export interface ActividadPendiente {
  usuario: string;
  origen: string;
  rama: string;
  archivos: ArchivoPendiente[];
  observado_en: string;
  local: boolean;
}

/** Datos para `crear_tarea` (#95). */
export interface DatosNuevaTarea {
  titulo: string;
  detalles?: string;
  tipo: TipoTarea;
  tarea_padre_id: string | null;
  sprint_id: string | null;
  backlog_id: string | null;
  con_fecha: boolean;
  fecha_limite: string | null;
}

export interface PlanEliminarCheckin {
  tarea_id: string;
  changeset: number;
  titulo: string;
  autor: string;
  rama: string;
}

export interface PlanDescarte { id: string; tarea_id: string; rama: string; todos: boolean; archivos: ArchivoPendiente[] }
export interface PendientesRespuesta {
  rama_actual: string; en_rama_esperada: boolean; archivos: string[];
  archivos_detallados?: ArchivoPendiente[]; actividad?: ActividadPendiente[];
}
export interface ResultadoDescarte { pendientes: PendientesRespuesta; error: string | null }

/** Datos para `crear_tarea_con_subtareas` (#95). */
export interface DatosNuevaTareaConSubtareas extends DatosNuevaTarea {
  subtareas: { tipo: TipoTarea; titulo: string; detalles?: string }[];
}

/** Campos editables con `editar_tarea` (#95). */
export interface CambiosEditarTarea {
  titulo?: string;
  detalles?: string;
  tipo?: TipoTarea;
  sprint_id?: string | null;
  backlog_id?: string | null;
  con_fecha?: boolean;
  fecha_limite?: string | null;
}

/** Merge que no se pudo hacer solo: archivos que hay que resolver en Unity VC (#107). */
export interface ConflictoMerge {
  origen: string;
  destino: string;
  archivos: string[];
  mensaje: string;
}

/** Respuesta de `autorizar_merge` (#107): o terminó la tarea, o hubo conflicto y nada cambió. */
export interface ResultadoAutorizacion {
  tareas: Tarea[];
  conflicto: ConflictoMerge | null;
}

/**
 * Qué ve la persona al abrir un workspace (`entrar_a_proyecto`, #89):
 * - `dentro`: entra con su rol; `configurado_ahora` = era el dueño del repo y el proyecto se configuró.
 * - `pendiente`: registrada, pero el Administrador todavía no confirma su rol.
 * - `no_registrado`: su correo no está en el proyecto.
 * - `esperar_dueno`: el proyecto no usa BranchBoard todavía y solo su dueño puede configurarlo.
 * - `solicitar_acceso`: el proyecto ya está en el servidor y la cuenta no es de su equipo: puede pedir acceso.
 */
export type EntradaProyecto =
  | {
      estado: 'dentro';
      email: string;
      rol: Rol;
      rol_verificado: boolean;
      proyecto: string;
      configurado_ahora: boolean;
      vistos?: Record<string, string>;
      /** Referencia para reabrirlo; añadida por el cliente después de comprobar el acceso. */
      destino?: DestinoProyecto;
    }
  | { estado: 'pendiente' | 'no_registrado' | 'esperar_dueno'; email: string; proyecto: string }
  | {
      estado: 'solicitar_acceso';
      email: string;
      proyecto: string;
      /** Repositorio de Unity VC: con él se envía o retira la solicitud. */
      org: string;
      repo: string;
      /** Ya pidió acceso y espera respuesta. */
      pendiente: boolean;
    };

/** Alguien que pidió entrar al proyecto (`listar_solicitudes_acceso`; solo Líderes y Administradores). */
export interface SolicitudAcceso {
  usuario_id: string;
  correo: string;
  nombre: string;
  apellido: string;
  mensaje: string;
  solicitado_en: string;
}

/** Un proyecto sin Unity VC que esta máquina ya abrió (`listar_proyectos_locales`). */
export interface ProyectoLocal {
  nombre: string;
  /** Carpeta del proyecto (la que tiene `branchboard-proyecto-local.json`). */
  ruta: string;
}

/** Cómo quedó "Subir este proyecto al servidor" (`subir_proyecto_al_servidor`, #245). */
export interface ResumenSubida {
  proyecto_id: string;
  miembros: number;
  invitados: number;
  filas: number;
  documentos: number;
  documentos_sin_archivo: number;
}

/** Datos de "Crear un nuevo proyecto" sin Unity VC (`crear_proyecto_local`). */
export interface NuevoProyectoLocal {
  /** Carpeta donde se crea la carpeta del proyecto (con el nombre del proyecto). */
  carpeta: string;
  proyecto: string;
  nombre: string;
  correo: string;
}

/** Estado concreto de Cloudflare WARP en esta máquina (#122). */
export type EstadoConexionWarp =
  | 'no_instalado'
  | 'conectado'
  | 'conectando'
  | 'desconectado'
  | 'sin_registro'
  | 'desconocido';

/** Respuesta de `estado_warp` y `alternar_warp` (#122). */
export interface EstadoWarp {
  instalado: boolean;
  conectado: boolean;
  conectando: boolean;
  estado: EstadoConexionWarp;
  detalle: string | null;
}

/** Respuesta de `instalar_warp` (#122). */
export interface ResultadoInstalacionWarp {
  instalado_ahora: boolean;
  abrio_descarga: boolean;
  estado: EstadoWarp;
  mensaje: string;
}

/** Estado de instalación de `cm` / Unity Version Control (#123). */
export interface EstadoCm {
  instalado: boolean;
  ruta: string | null;
}

/** Respuesta de `instalar_cm` (#123). */
export interface ResultadoInstalacionCm {
  instalado_ahora: boolean;
  abrio_descarga: boolean;
  estado: EstadoCm;
  mensaje: string;
}

/** Estado actual de la sesión de Unity Version Control (`cm whoami`, #124). */
export interface EstadoSesionUnityVc {
  activa: boolean;
  email: string | null;
  abrio_asistente: boolean;
  /** Se entró con Unity pero no se abrió la sesión del servidor de BranchBoard (#237): por qué. */
  aviso_servidor?: string | null;
}

/** Resultado del comando `reconectar_unity_vc` (#124). */
export interface ResultadoReconexionUnityVc {
  email: string;
  reconectado: boolean;
  abrio_asistente: boolean;
  mensaje: string;
}

/** Repositorio del servidor de Unity VC (`cm repo list`, #125). */
export interface ProyectoServidor {
  nombre: string;
  repo: string;
  org: string;
  tiene_db_branchboard: boolean;
  /** Rol de la cuenta en el proyecto del servidor de BranchBoard, si el repo ya está allí (#240). */
  rol_servidor?: Rol | null;
}

/** Un proyecto del servidor de BranchBoard del que la cuenta es miembro (`listar_proyectos_del_servidor`, #240). */
export interface ProyectoDeLaCuenta {
  id: string;
  nombre: string;
  unity_org: string | null;
  unity_repo: string | null;
  rol: Rol;
}

/** Cómo quedó el proyecto abierto respecto al servidor (`vincular_proyecto_servidor`, #240). */
export type VinculoServidor =
  | { estado: 'vinculado'; proyecto_id: string; ahora: boolean }
  | { estado: 'no_es_miembro' }
  | { estado: 'con_equipo_local' };

/** Texto de la etiqueta de un repo en "Cargar proyecto": "Con tareas", con el rol si ya está en el servidor. */
export const etiquetaProyectoServidor = (p: ProyectoServidor): string =>
  p.rol_servidor ? `Con tareas · ${p.rol_servidor}` : p.tiene_db_branchboard ? 'Con tareas' : 'Sin tareas';

/** Progreso emitido por el evento `clonado-progreso` (#125). */
export interface ProgresoClonado {
  porcentaje: number;
  mensaje: string;
}

export interface ResultadoProyectoNuevo {
  workspace: WorkspaceUnityVC;
  entrada: EntradaProyecto;
}

/** Extrae los proyectos padre de Unity VC Cloud (`Proyecto/Repo`) presentes en el servidor (#126). */
export function proyectosPadreUnity(servidor: ProyectoServidor[]): string[] {
  return Array.from(
    new Set(
      servidor
        .map((p) => p.repo.split('@')[0] ?? '')
        .filter((r) => r.includes('/'))
        .map((r) => r.split('/')[0])
        .filter(Boolean),
    ),
  );
}

// ───────── Comandos ─────────

/** Un ajuste de `configuracion_proyecto` tal como lo guarda el backend (#127). */
export interface AjusteProyecto {
  clave: string;
  valor: string;
  actualizado_por: string;
  fecha_actualizacion: string;
}

/** Las copias de seguridad de este equipo (`listar_backups`, solo Administrador). */
export interface ListaBackups {
  actual: Backup;
  copias: Backup[];
}

/** Nombre e imagen del proyecto entero (#127). `imagen` es una `data:` URL o `null`. */
export interface ConfiguracionProyecto {
  nombre: string | null;
  imagen: string | null;
}

/** Nombre corto del repositorio de un workspace ("Proyecto/Repo@org@unity" → "Repo"); si no hay, el del workspace. */
export const nombreDeRepo = (ws: { repo: string; nombre: string }) => ws.repo.split('@')[0]?.split('/').pop() || ws.nombre;

/**
 * Un workspace por repositorio, para no mostrar el mismo proyecto varias veces (Unity VC permite varios
 * workspaces del mismo repo). Se queda con el abierto ahora, si es uno de ellos; si no, con el primero.
 */
export function unoPorRepo<T extends { repo: string; nombre: string }>(lista: T[], actual?: string | null): T[] {
  const porRepo = new Map<string, T>();
  for (const ws of lista) {
    const clave = ws.repo.toLowerCase() || ws.nombre.toLowerCase();
    const previo = porRepo.get(clave);
    if (!previo || (ws.nombre === actual && previo.nombre !== actual)) porRepo.set(clave, ws);
  }
  return [...porRepo.values()];
}

// Cuentas del mockup del navegador (solo en memoria).
const cuentasMockup = new Map<string, { cuenta: Cuenta; clave: string }>();

function conDestino(entrada: EntradaProyecto, destino: DestinoProyecto): EntradaProyecto {
  return entrada.estado === 'dentro' ? { ...entrada, destino } : entrada;
}

/** Todo el chat visible para quien usa la app (`obtener_chat`). */
export interface EstadoChat {
  grupos: GrupoChat[];
  mensajes: Mensaje[];
  conversaciones_sin_leer: string[];
  eliminados: Record<string, string>;
  silenciados: Record<string, string | null>;
  fijados: FijadoChat[];
  reacciones: ReaccionChat[];
}

export const api = {
  listarUsuarios: (mockup: () => UsuarioVisible[]) => llamar<UsuarioVisible[]>('listar_usuarios', undefined, mockup),
  crearUsuario: (email: string, rol: Rol) => llamar<Usuario>('crear_usuario', { email, rol }, () => { throw new Error('Solo en la app de escritorio'); }),
  cambiarRol: (email: string, rol: Rol) => llamar<void>('cambiar_rol', { email, rol }, () => undefined),
  eliminarUsuario: (email: string) => llamar<void>('eliminar_usuario', { email }, () => undefined),
  solicitarAcceso: (org: string, repo: string, mensaje: string) =>
    llamar<void>('solicitar_acceso', { org, repo, mensaje }, () => undefined),
  retirarSolicitudAcceso: (org: string, repo: string) =>
    llamar<void>('retirar_solicitud_acceso', { org, repo }, () => undefined),
  listarSolicitudesAcceso: () => llamar<SolicitudAcceso[]>('listar_solicitudes_acceso', undefined, () => []),
  aprobarSolicitudAcceso: (usuarioId: string, rol: Rol) =>
    llamar<void>('aprobar_solicitud_acceso', { usuarioId, rol }, () => undefined),
  rechazarSolicitudAcceso: (usuarioId: string) =>
    llamar<void>('rechazar_solicitud_acceso', { usuarioId }, () => undefined),
  eliminarProyecto: (confirmacion: string, mockup: () => { repo: string; nombre: string }) =>
    llamar<{ repo: string; nombre: string }>('eliminar_proyecto', { confirmacion }, mockup),
  diffRama: (tareaId: string) => llamar<Diferencias>('diff_rama', { tareaId }, diffEjemplo),
  diffChangeset: (tareaId: string, hash: string) =>
    llamar<Diferencias>('diff_changeset', { tareaId, hash }, diffEjemplo),
  diffArchivo: (tareaId: string, ruta: string, hash?: string) =>
    llamar<ArchivoDiff>('diff_archivo', { tareaId, ruta, hash: hash ?? null }, () => {
      const archivo = diffEjemplo().archivos.find((a) => a.ruta === ruta);
      if (!archivo) throw new Error('El archivo no forma parte de estas diferencias.');
      return archivo;
    }),
  /** Comando de prueba: `"pong"` si el backend responde. */
  ping: () => llamar<string>('ping', undefined, () => 'pong (mockup)'),

  estadoMcp: () => llamar<EstadoMcp>('estado_mcp', undefined, () => mcpMockup),
  activarMcp: (activo: boolean) =>
    llamar<EstadoMcp>('activar_mcp', { activo }, () => (mcpMockup = { ...mcpMockup, activo, clave: activo ? 'clave-de-ejemplo' : null })),
  soloLecturaMcp: (valor: boolean) =>
    llamar<EstadoMcp>('solo_lectura_mcp', { valor }, () => (mcpMockup = { ...mcpMockup, solo_lectura: valor })),
  renovarClaveMcp: () => llamar<EstadoMcp>('renovar_clave_mcp', undefined, () => mcpMockup),
  /** La IA conectada cambió algo del proyecto abierto. */
  alCambioMcp: async (avisar: () => void): Promise<() => void> => {
    if (!enTauri()) return () => {};
    return listen('mcp-cambio', () => avisar());
  },

  /** `true` mientras haya una operación larga (`cm`) corriendo. */
  hayOperacionEnCurso: () => llamar<boolean>('hay_operacion_en_curso', undefined, () => false),

  /** Cierra el proyecto abierto en el backend. Falla si hay una operación de `cm` a la mitad. */
  cerrarProyecto: () => llamar<void>('cerrar_proyecto', undefined, () => undefined),

  /**
   * Avisa cada vez que se intentó cerrar la ventana con una operación en curso y el backend
   * canceló el cierre. Devuelve la función para dejar de escuchar. En el navegador nunca ocurre.
   */
  alCierreBloqueado: async (avisar: () => void): Promise<() => void> => {
    if (!enTauri()) return () => {};
    return listen('cierre-bloqueado', () => avisar());
  },

  /** Sesión SSO caducada detectada por el polling del backend (#203). */
  alSesionUnityVcCaducada: async (avisar: () => void): Promise<() => void> => {
    if (!enTauri()) return () => {};
    return listen(EVENTO_SESION_CADUCADA, () => avisar());
  },

  /** Cuántos cambios del proyecto abierto esperan subir al servidor (#238). En el mockup, 0. */
  eventosPorSubir: () => llamar<number>('eventos_por_subir', undefined, () => 0),

  /** Estado de la bandeja de salida después de cada intento de subida del backend (cada 15 s, #238). */
  alBandejaSalida: async (avisar: (estado: EstadoBandeja) => void): Promise<() => void> => {
    if (!enTauri()) return () => {};
    return listen<EstadoBandeja>(EVENTO_BANDEJA_SALIDA, (e) => avisar(e.payload));
  },

  /**
   * Entra al proyecto del workspace de `carpeta`: el backend lee `cm whoami`, el repo del workspace y,
   * si el proyecto no tiene datos, si quien entra es su dueño. En el mockup responde `mockup()`, que
   * simula lo mismo con los datos de ejemplo.
   */
  entrarAProyecto: (carpeta: string, mockup: () => EntradaProyecto) =>
    llamar<EntradaProyecto>('entrar_a_proyecto', { carpeta }, mockup).then((e) => conDestino(e, { tipo: 'unity', ruta: carpeta })),

  // Proyectos sin Unity VC: una carpeta con `branchboard-proyecto-local.json` (ver "Proyectos sin Unity VC"
  // en BACKEND.md). Sin contraseña desde #243.
  /** Crea la carpeta del proyecto dentro de `datos.carpeta` y lo abre como Administrador. */
  crearProyectoLocal: (datos: NuevoProyectoLocal, mockup: () => { ruta: string; entrada: EntradaProyecto }) =>
    llamar<{ ruta: string; entrada: EntradaProyecto }>('crear_proyecto_local', { datos }, mockup)
      .then((r) => ({ ...r, entrada: conDestino(r.entrada, { tipo: 'local', ruta: r.ruta }) })),
  /** Abre el proyecto local de `carpeta` (si tiene la marca de BranchBoard). */
  abrirProyectoLocal: (carpeta: string, mockup: () => EntradaProyecto) =>
    llamar<EntradaProyecto>('abrir_proyecto_local', { carpeta }, mockup).then((e) => conDestino(e, { tipo: 'local', ruta: carpeta })),
  /** Crea un proyecto sin Unity VC en el servidor (la cuenta queda Administradora) y lo abre (#240). */
  crearProyectoServidor: (nombre: string, mockup: () => EntradaProyecto) =>
    llamar<EntradaProyecto>('crear_proyecto_servidor', { nombre }, mockup).then(async (e) => {
      if (e.estado !== 'dentro') return e;
      // El nombre no identifica al proyecto (puede cambiar o repetirse).
      const id = await llamar<string | null>('proyecto_en_el_servidor', undefined, () => null).catch(() => null);
      return id ? conDestino(e, { tipo: 'servidor', id }) : e;
    }),
  /** Abre un proyecto del servidor de la cuenta; en una PC sin sus datos los crea (#240). */
  abrirProyectoServidor: (id: string, mockup: () => EntradaProyecto) =>
    llamar<EntradaProyecto>('abrir_proyecto_servidor', { id }, mockup).then((e) => conDestino(e, { tipo: 'servidor', id })),
  /** Id del proyecto abierto en el servidor, o `null` si todavía no está (#245). */
  proyectoEnElServidor: () => llamar<string | null>('proyecto_en_el_servidor', undefined, () => null),
  /** Sube al servidor el proyecto abierto con su equipo, sus datos y sus documentos (solo Administrador, #245). */
  subirProyectoAlServidor: () =>
    llamar<ResumenSubida>('subir_proyecto_al_servidor', undefined, () => {
      throw new ErrorBackend('validacion', 'Solo en la app de escritorio');
    }),
  /** Proyectos locales que ya se abrieron en esta máquina ("Recientes"). */
  listarProyectosLocales: (mockup: () => ProyectoLocal[]) =>
    llamar<ProyectoLocal[]>('listar_proyectos_locales', undefined, mockup),
  /** Guarda el proyecto local abierto como `.bbproyecto` ("Guardar como" lo abre el backend). `null` si se cancela. */
  exportarProyectoLocal: () => llamar<string | null>('exportar_proyecto_local', undefined, () => null),
  /** Pide un `.bbproyecto` y lo descomprime dentro de `carpeta`. `null` si se cancela. */
  importarProyectoLocal: (carpeta: string) =>
    llamar<ProyectoLocal | null>('importar_proyecto_local', { carpeta }, () => null),

  /**
   * Abre el explorador de carpetas del sistema (lo abre el backend) y responde la carpeta elegida, o
   * `null` si se cancela. En el navegador no hay acceso al disco: responde `null`.
   */
  elegirCarpeta: (titulo?: string) => llamar<string | null>('elegir_carpeta', { titulo }, () => null),
  /** Explorador de archivos del sistema (varios a la vez); `null` si se cancela o en el navegador. */
  /**
   * Ventana "Guardar como" para elegir dónde crear una carpeta nueva y su nombre. Devuelve la ruta completa
   * (la carpeta todavía no existe) o `null` si se cancela o en el navegador.
   */
  elegirCarpetaNueva: (titulo?: string, nombre?: string) =>
    llamar<string | null>('elegir_carpeta_nueva', { titulo, nombre }, () => null),
  elegirArchivos: (titulo?: string, extensiones?: string[]) =>
    llamar<string[] | null>('elegir_archivos', { titulo, extensiones }, () => null),

  // ── Archivos de una tarea (`recursos.rs`). `delEquipo`: la ruta es de un archivo que aún no se guarda. ──
  /** Comprueba formato, contenido y tamaño de los archivos elegidos. */
  revisarRecursos: (archivos: string[], clases: Clase[]) =>
    llamar<ArchivoRevisado[]>('revisar_recursos', { archivos, clases }, () => ejemplo.revisarEjemplo(archivos, clases)),
  listarAssets: (carpeta: string) => llamar<ListaAssets>('listar_assets', { carpeta }, () => ejemplo.listarEjemplo(carpeta)),
  buscarAssets: (texto: string, clases: Clase[]) =>
    llamar<ListaAssets>('buscar_assets', { texto, clases }, () => ejemplo.buscarEjemplo(texto, clases)),
  /** Imagen reducida; `null` si no se puede dibujar. */
  miniaturaRecurso: (ruta: string, lado: number, delEquipo: boolean) =>
    llamar<string | null>('miniatura_recurso', { ruta, lado, delEquipo }, () => ejemplo.urlEjemplo(ruta)),
  /** Dirección para `<img>`, `<audio>` y `<video>`: el archivo se lee por partes, no entero. */
  urlParaVer: async (ruta: string, delEquipo: boolean) => {
    const r = await llamar<string>('ruta_para_ver', { ruta, delEquipo }, () => ejemplo.urlEjemplo(ruta));
    return enTauri() ? convertFileSrc(r) : r;
  },
  /** Texturas y materiales que nombra un modelo y están cerca de él, con rutas como la suya. */
  partesModelo: (ruta: string, delEquipo: boolean) =>
    llamar<{ nombre: string; ruta: string }[]>('partes_modelo', { ruta, delEquipo }, () => ejemplo.partesEjemplo(ruta)),
  leerScript: (ruta: string, delEquipo: boolean) =>
    llamar<TextoScript>('leer_script', { ruta, delEquipo }, () => ejemplo.scriptEjemplo(ruta)),
  clasesDeScript: (texto: string) =>
    llamar<string[]>('clases_de_script', { texto }, () => ejemplo.clasesEjemplo(texto)),
  ondaAudio: (origen: string) => llamar<Onda>('onda_audio', { origen }, () => ejemplo.ondaEjemplo(origen)),
  /** Los que ya están en la rama de la tarea, enviados o no. */
  recursosDeTarea: (tareaId: string) =>
    llamar<ElementoAssets[]>('recursos_de_tarea', { tareaId }, () => ejemplo.deTareaEjemplo(tareaId)),
  /** Guarda en la carpeta del proyecto de este equipo. No hace check-in. */
  asignarRecurso: (datos: DatosAsignacion) =>
    llamar<Asignacion>('asignar_recurso', { datos }, () => ejemplo.asignarEjemplo(datos)),

  /** Recibe los eventos del servidor y los aplica a la base local. */
  sincronizarEventos: () =>
    llamar<ResumenSincronizacion>('sincronizar_eventos', undefined, () => ({
      aplicados: 0,
      descartados: 0,
      desconocidos: 0,
      ilegibles: 0,
    })),

  /** Todas las tareas del proyecto abierto (#95). */
  listarTareas: (mockup: () => Tarea[]) => llamar<Tarea[]>('listar_tareas', undefined, mockup),

  /** Crea una tarea (#95). */
  crearTarea: (datos: DatosNuevaTarea, mockup: () => Tarea) =>
    llamar<Tarea>('crear_tarea', { datos }, mockup),

  /** Crea una tarea y sus subtareas iniciales (#95). */
  crearTareaConSubtareas: (datos: DatosNuevaTareaConSubtareas, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('crear_tarea_con_subtareas', { datos }, mockup),

  /** Edita los campos de una tarea (creador sobre su pendiente, o Líder/Administrador, #95). */
  editarTarea: (id: string, campos: CambiosEditarTarea, mockup: () => Tarea) =>
    llamar<Tarea>('editar_tarea', { id, campos }, mockup),

  /** Mete una tarea que ya existe dentro de otra (#330). Devuelve la movida y la general de la que salió, si había. */
  moverTarea: (id: string, padreId: string, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('mover_tarea', { id, padreId }, mockup),

  /**
   * Toma la tarea `id` (#96): crea en Unity VC las ramas que falten en la cadena (desde la tarea
   * general hasta `id`), cambia el workspace local a ella con `cm switch` y publica el evento en
   * `ops/`. Devuelve las tareas de la cadena actualizadas.
   */
  tomarTarea: (id: string, mockup: () => Tarea[], llevarCambios = false) =>
    llamar<Tarea[]>('tomar_tarea', { id, llevarCambios }, mockup),

  /** Asigna la tarea `id` a `email` (Líder/Admin, #98) sin cambiar el workspace local. */
  asignarTarea: (id: string, email: string, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('asignar_tarea', { id, email }, mockup),

  /** Suelta la tarea `id` (#98) si ni ella ni sus subtareas tienen check-ins. */
  desasignarTarea: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('desasignar_tarea', { id }, mockup),
  /** "Nadie" en Asignar (Líder/Administrador): con check-ins solo quita el responsable. */
  quitarResponsable: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('quitar_responsable', { id }, mockup),

  /** Cambia el estado de `id` con recálculo de padres y aviso de préstamos (#99). */
  cambiarEstado: (
    id: string,
    nuevoEstado: EstadoTarea,
    mockup: () => { tareas: Tarea[]; aviso_prestamos: string[] },
  ) =>
    llamar<{ tareas: Tarea[]; aviso_prestamos: string[] }>(
      'cambiar_estado',
      { id, nuevoEstado },
      mockup,
    ),

  /** Borra commits, préstamos y cambios sin check-in y revierte la rama (#100). */
  borrarProgreso: (id: string, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('borrar_progreso', { id }, mockup),

  /** Reabre una tarea terminada a 'en revisión' con motivo obligatorio (#100). */
  reabrirTarea: (id: string, motivo: string, mockup: () => Tarea) =>
    llamar<Tarea>('reabrir_tarea', { id, motivo }, mockup),

  /** Aprueba una tarea pendiente (Líder/Admin, #101). */
  aprobarTarea: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('aprobar_tarea', { id }, mockup),

  /** Aprueba varias tareas pendientes en una operación (Líder/Admin, #101). */
  aprobarTareas: (ids: string[], mockup: () => Tarea[]) =>
    llamar<Tarea[]>('aprobar_tareas', { ids }, mockup),

  /** Edita y aprueba una tarea pendiente en un solo comando (Líder/Admin, #101). */
  editarYAprobarTarea: (id: string, campos: CambiosEditarTarea, mockup: () => Tarea) =>
    llamar<Tarea>('editar_y_aprobar_tarea', { id, campos }, mockup),

  /** "Eliminar todo" de la Papelera: borra para siempre lo que la persona puede borrar (#333). */
  vaciarPapelera: (mockup: () => { tareas: Tarea[]; ramas_sin_borrar: string[] }) =>
    llamar<{ tareas: Tarea[]; ramas_sin_borrar: string[] }>('vaciar_papelera', undefined, mockup),

  /** Envía una advertencia al creador de una tarea pendiente sin aprobarla (#101). */
  advertirTareaPendiente: (id: string, mensaje: string, mockup: () => void) =>
    llamar<void>('advertir_tarea_pendiente', { id, mensaje }, mockup),

  /** Lista las ediciones pendientes de aprobación (#102). */
  listarEdicionesPendientes: (mockup: () => EdicionPendiente[]) =>
    llamar<EdicionPendiente[]>('listar_ediciones_pendientes', undefined, mockup),

  /** Propone una edición de título/detalles sobre una tarea en 'por hacer' (#102). */
  proponerEdicion: (
    id: string,
    titulo: string,
    detalles: string,
    motivo?: string | null,
    mockup?: () => { tarea: Tarea; edicion: EdicionPendiente },
  ) =>
    llamar<{ tarea: Tarea; edicion: EdicionPendiente }>(
      'proponer_edicion',
      { id, titulo, detalles, motivo: motivo ?? null },
      mockup ?? (() => ({}) as { tarea: Tarea; edicion: EdicionPendiente }),
    ),

  /** Aprueba una edición pendiente manteniendo los nuevos valores (#102). */
  aprobarModificacion: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('aprobar_modificacion', { id }, mockup),

  /** Aprueba varias ediciones pendientes en una operación (#102). */
  aprobarModificaciones: (ids: string[], mockup: () => Tarea[]) =>
    llamar<Tarea[]>('aprobar_modificaciones', { ids }, mockup),

  /** Rechaza una edición pendiente y restaura los valores anteriores (#102). */
  rechazarModificacion: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('rechazar_modificacion', { id }, mockup),

  /** Lista la Papelera ordenada de la eliminación más reciente a la más antigua (#103). */
  listarPapelera: (mockup: () => Tarea[]) =>
    llamar<Tarea[]>('listar_papelera', undefined, mockup),

  /** Manda una tarea (y sus subtareas activas en cascada) a la Papelera (Líder/Admin, #103). */
  eliminarTarea: (id: string, justificacion: string, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('eliminar_tarea', { id, justificacion }, mockup),

  /** Purga definitivamente una tarea de la Papelera y sus subtareas en Papelera (Líder/Admin, #103). */
  eliminarDefinitivamente: (id: string, mockup: () => { tareas: Tarea[]; ramas_sin_borrar: string[] }) =>
    llamar<{ tareas: Tarea[]; ramas_sin_borrar: string[] }>('eliminar_definitivamente', { id }, mockup),

  /** Saca de la Papelera una tarea y las que se eliminaron junto con ella (Líder/Admin). */
  restaurarTarea: (id: string, mockup: () => Tarea[]) => llamar<Tarea[]>('restaurar_tarea', { id }, mockup),

  listarComentarios: (id: string) =>
    llamar<Comentario[]>('listar_comentarios', { id }, () => comentariosMockup.filter((c) => c.tarea_id === id)),

  comentarTarea: (id: string, texto: string, yo: string) =>
    llamar<Comentario>('comentar_tarea', { id, texto }, () => {
      const nuevo = { id: crypto.randomUUID(), tarea_id: id, autor: yo, texto, fecha: new Date().toISOString(), ia: null };
      comentariosMockup.push(nuevo);
      return nuevo;
    }),

  /** Cambia el workspace local de vuelta a `/main/dev` (notificación de doble toma, #97). */
  volverADev: () => llamar<string>('volver_a_dev', undefined, () => '/main/dev'),

  /** Elige el revisor de una tarea en revisión (Líder/Admin sin revisor; solo Admin si ya tiene, #107). */
  asignarRevision: (id: string, email: string, mockup: () => Tarea) =>
    llamar<Tarea>('asignar_revision', { id, email }, mockup),

  /**
   * Autoriza el merge de la rama de `id` hacia `dev` (tarea general) o hacia la rama de su tarea
   * padre (subtarea), del lado del servidor (#107). Si hay conflicto, la tarea no cambia y
   * `conflicto` trae los archivos para la alerta; si no, `tareas` ya viene con ella terminada.
   */
  logsUnityParaTerminar: (tareaId: string) =>
    llamar<LogsUnity>('logs_unity_para_terminar', { tareaId }, () => ({
      archivo: null, modificado: null, contenido: '', recortado: false, aviso: null,
    })),

  autorizarMerge: (id: string, mockup: () => ResultadoAutorizacion) =>
    llamar<ResultadoAutorizacion>('autorizar_merge', { id }, mockup),

  /** Rechaza una revisión con motivo: la tarea y sus subtareas vuelven a producción (#107). */
  rechazarRevision: (id: string, motivo: string, mockup: () => Tarea[]) =>
    llamar<Tarea[]>('rechazar_revision', { id, motivo }, mockup),

  /**
   * "Resolver en Unity VC" de la alerta de conflicto (#207): deja el workspace en la rama `destino`
   * (falla si hay cambios sin check-in) y abre Unity VC en su Branch Explorer. En el mockup no abre nada.
   */
  abrirResolucionConflicto: (destino: string) =>
    llamar<{ rama_actual: string; workspace: string }>('abrir_resolucion_conflicto', { destino }, () => ({
      rama_actual: destino,
      workspace: '',
    })),

  /** Revisa ramas activas y rama del workspace en Unity VC (#104, #106, #109, #111). */
  revisarActualizaciones: (tareaId?: string) =>
    llamar<ResumenPolling>(
      'revisar_actualizaciones',
      { tareaId: tareaId ?? null },
      () => ({
        rama_actual: null,
        tareas_modificadas: [],
        tareas_cerradas: [],
        espera_creada: null,
        espera_quitada: null,
        tocados_detectados: [],
        alerta_rama_ajena: null,
        sprints_actualizados: [],
        inactividad_notificada: [],
      })
    ),

  /**
   * Escucha los cambios del equipo que llegaron del servidor y ya se aplicaron (#239). El backend
   * consulta el servidor cada 5 s y solo avisa cuando aplicó algo.
   */
  alEventosRecibidos: async (
    alRecibir: (resumen: ResumenSincronizacion) => void
  ): Promise<() => void> => {
    if (!enTauri()) return () => undefined;
    return listen<ResumenSincronizacion>('eventos-recibidos', (e) => alRecibir(e.payload));
  },

  /** Escucha actualizaciones periódicas detectadas en Unity VC (#104, #112). */
  alUnityActualizado: async (alActualizar: (resumen: ResumenPolling) => void): Promise<() => void> => {
    if (!enTauri()) return () => undefined;
    return listen<ResumenPolling>('unity-vc-actualizado', (e) => alActualizar(e.payload));
  },

  /** Escucha alertas en tiempo real cuando hay cambios en `dev` o una rama ajena (#111). */
  alAlertaRamaAjena: async (alAlertar: (alerta: AlertaRamaAjena) => void): Promise<() => void> => {
    if (!enTauri()) return () => undefined;
    return listen<AlertaRamaAjena>('alerta-rama-ajena', (e) => alAlertar(e.payload));
  },

  /** Lista cambios sin check-in del workspace y valida la rama esperada (#105). */
  cambiosPendientes: (rama?: string | null) =>
    llamar<PendientesRespuesta>(
      'cambios_pendientes',
      { rama: rama ?? null },
      () => ({ rama_actual: '/main/dev', en_rama_esperada: true, archivos: [] })
    ),
  listarActividadPendiente: () => llamar<ActividadPendiente[]>('listar_actividad_pendiente', undefined, () => []),
  prepararDescartarPendientes: (tareaId: string, ruta: string | null, mockup: () => PlanDescarte) =>
    llamar<PlanDescarte>('preparar_descartar_pendientes', { tareaId, ruta }, mockup),
  descartarPendientes: (planId: string, mockup: () => ResultadoDescarte) =>
    llamar<ResultadoDescarte>('descartar_pendientes', { planId, confirmacion: 'descartar' }, mockup),

  /**
   * Cambios entrantes de la rama de `tareaId` que el workspace de esta máquina no tiene (#110).
   * Local: depende del workspace. Si `en_rama` es false, el workspace está en otra rama.
   */
  cambiosEntrantes: (tareaId: string, mockup: () => CambiosEntrantes) =>
    llamar<CambiosEntrantes>('cambios_entrantes', { tareaId }, mockup),

  /**
   * Une al workspace TODOS los cambios entrantes de la rama de `tareaId` (`cm update .`, #110).
   * Unity VC no permite unir una sola subtarea: `cm update` trae la rama hasta su cabeza.
   */
  unirCambiosEntrantes: (tareaId: string, mockup: () => CambiosEntrantes) =>
    llamar<CambiosEntrantes>('unir_cambios_entrantes', { tareaId }, mockup),

  /** Cambia el workspace local hacia la rama de `id` (#105). */
  cambiarARamaTarea: (id: string) =>
    llamar<string>('cambiar_a_rama_tarea', { id }, () => '/main/dev'),

  /** Como `cambiarARamaTarea`, pero los cambios sin enviar se van con la carpeta. */
  llevarCambiosATarea: (id: string, mockup: () => string) =>
    llamar<string>('llevar_cambios_a_tarea', { id }, mockup),

  /** Cambios guardados para después de la propia cuenta (shelves de Unity VC). */
  cambiosGuardados: () => llamar<CambiosGuardados[]>('cambios_guardados', {}, () => []),
  guardarCambios: (tareaId: string, mockup: () => CambiosGuardados) =>
    llamar<CambiosGuardados>('guardar_cambios', { tareaId }, mockup),
  recuperarCambios: (tareaId: string, shelve: number, mockup: () => string) =>
    llamar<string>('recuperar_cambios', { tareaId, shelve }, mockup),
  descartarGuardados: (tareaId: string, shelve: number) =>
    llamar<void>('descartar_guardados', { tareaId, shelve }, () => undefined),

  /** Comprueba el autor, el orden y las restricciones reales antes de confirmar. */
  prepararEliminarCheckin: (tareaId: string, hash: string, mockup: () => PlanEliminarCheckin) =>
    llamar<PlanEliminarCheckin>('preparar_eliminar_checkin', { tareaId, hash }, mockup),

  eliminarCheckin: (tareaId: string, hash: string, mockup: () => Commit[]) =>
    llamar<Commit[]>('eliminar_checkin', { tareaId, hash, confirmacion: 'eliminar' }, mockup),

  /** Lista check-ins cacheados de una tarea o de todo el proyecto (#112). */
  listarCommits: (tareaId?: string | null, mockup?: () => Commit[]) =>
    llamar<Commit[]>(
      'listar_commits',
      { tareaId: tareaId ?? null },
      mockup ?? (() => []),
    ),

  /** Cambia el workspace a la rama/changeset de la tarea y abre el Editor de Unity (#112). */
  abrirEnUnity: (
    tareaId: string,
    rama: string,
    changeset?: string | null,
    mockup?: () => { rama_actual: string; changeset?: number | null; ejecutable: string; usa_hub: boolean; ya_abierto?: boolean },
  ) =>
    llamar<{ rama_actual: string; changeset?: number | null; ejecutable: string; usa_hub: boolean; ya_abierto?: boolean }>(
      'abrir_en_unity',
      { tareaId, rama, changeset: changeset ?? null },
      mockup ??
        (() => ({
          rama_actual: rama,
          changeset: changeset ? Number(changeset) || null : null,
          ejecutable: 'Unity.exe',
          usa_hub: false,
        })),
    ),

  /** Hace check-in en Unity VC desde BranchBoard con título, descripción y tipo (#105). */
  hacerCheckin: (
    rama: string,
    titulo: string,
    descripcion: string,
    tipo: TipoTarea,
    mockup?: () => Commit,
  ) =>
    llamar<Commit>(
      'hacer_checkin',
      { rama, titulo, descripcion, tipo },
      mockup ?? (() => ({}) as Commit),
    ),

  /** Convierte la subtarea "En espera" en subtarea normal llevándose los cambios a su rama nueva (#106). */
  crearRamaDesdeEspera: (
    esperaId: string,
    titulo: string,
    detalles: string,
    tipo: TipoTarea,
    mockup?: () => Tarea,
  ) =>
    llamar<Tarea>(
      'crear_rama_desde_espera',
      { esperaId, titulo, detalles, tipo },
      mockup ?? (() => ({}) as Tarea),
    ),

  /** Lista los préstamos de una tarea o del proyecto completo (#108). */
  listarCambiosPrestados: (tareaId?: string | null, mockup?: () => CambioTraido[]) =>
    llamar<CambioTraido[]>(
      'listar_cambios_prestados',
      { tareaId: tareaId ?? null },
      mockup ?? (() => []),
    ),

  /** Trae cambios prestados de otra tarea (todos o un commit puntual) mediante cherry-pick (#108). */
  traerCambios: (
    destinoId: string,
    origenId: string,
    hash?: string | null,
    mockup?: () => CambioTraido,
  ) =>
    llamar<CambioTraido>(
      'traer_cambios',
      { destinoId, origenId, hash: hash ?? null },
      mockup ?? (() => ({}) as CambioTraido),
    ),

  /** Devuelve un préstamo mediante merge sustractivo, conservando el historial (#108). */
  devolverCambiosPrestados: (prestamoId: string, mockup?: () => CambioTraido) =>
    llamar<CambioTraido>(
      'devolver_cambios_prestados',
      { prestamoId },
      mockup ?? (() => ({}) as CambioTraido),
    ),

  /**
   * Tarea roja (#225), solo Líder/Administrador: crea la rama de la tarea, le pasa los check-ins directos
   * de `main`/`dev` (cherrypick) y los revierte de ahí. Devuelve la tarea ya fuera de rojo.
   */
  trasladarCambiosDirectos: (id: string, mockup: () => Tarea) =>
    llamar<Tarea>('trasladar_cambios_directos', { id }, mockup),

  /** Restaura los archivos prestados que se modificaron y hace check-in automático (#109). */
  eliminarCambiosAjenos: (prestamoId: string, mockup?: () => CambioTraido) =>
    llamar<CambioTraido>(
      'eliminar_cambios_ajenos',
      { prestamoId },
      mockup ?? (() => ({}) as CambioTraido),
    ),

  /** Lista todos los sprints y backlogs del proyecto (#113). */
  listarSprints: (mockup?: () => Sprint[]) =>
    llamar<Sprint[]>('listar_sprints', undefined, mockup ?? (() => [])),

  /** Crea un sprint (`conFecha = true`) o backlog (`conFecha = false`), solo Líder/Admin (#113). */
  crearSprint: (
    nombre: string,
    descripcion: string,
    conFecha: boolean,
    duracionDias?: number | null,
    mockup?: () => Sprint,
  ) =>
    llamar<Sprint>(
      'crear_sprint',
      { nombre, descripcion, conFecha, duracionDias: duracionDias ?? null },
      mockup ?? (() => ({}) as Sprint),
    ),

  /** Asigna o quita una tarea de un sprint (#113). */
  asignarTareaASprint: (
    tareaId: string,
    sprintId?: string | null,
    mockup?: () => Tarea,
  ) =>
    llamar<Tarea>(
      'asignar_tarea_a_sprint',
      { tareaId, sprintId: sprintId ?? null },
      mockup ?? (() => ({}) as Tarea),
    ),

  /** Asigna o quita una tarea de un backlog (#113). */
  asignarTareaABacklog: (
    tareaId: string,
    backlogId?: string | null,
    mockup?: () => Tarea,
  ) =>
    llamar<Tarea>(
      'asignar_tarea_a_backlog',
      { tareaId, backlogId: backlogId ?? null },
      mockup ?? (() => ({}) as Tarea),
    ),

  /** Mueve al sprint las tareas libres del backlog (`backlogId = null` usa las sin backlog, #113). */
  asignarBacklogASprint: (
    backlogId: string | null | undefined,
    sprintId: string,
    mockup?: () => Tarea[],
  ) =>
    llamar<Tarea[]>(
      'asignar_backlog_a_sprint',
      { backlogId: backlogId ?? null, sprintId },
      mockup ?? (() => []),
    ),

  /** Cierra manualmente un sprint o backlog y genera su reporte final, solo Administrador (#114). */
  cerrarSprint: (sprintId: string, mockup?: () => Sprint) =>
    llamar<Sprint>('cerrar_sprint', { sprintId }, mockup ?? (() => ({}) as Sprint)),

  /** Datos calculados para la gráfica de Avance de un sprint (#115). */
  datosAvanceSprint: (sprintId: string, mockup?: () => AvanceSprint) =>
    llamar<AvanceSprint>('datos_avance_sprint', { sprintId }, mockup ?? (() => ({}) as AvanceSprint)),

  /** Datos calculados para la gráfica de Avance de un backlog (#115). */
  datosAvanceBacklog: (backlogId: string, mockup?: () => AvanceBacklog) =>
    llamar<AvanceBacklog>(
      'datos_avance_backlog',
      { backlogId },
      mockup ?? (() => ({}) as AvanceBacklog),
    ),

  /** Datos calculados para la vista General de Avance (#115). */
  datosAvanceGeneral: (mockup?: () => AvanceBacklog) =>
    llamar<AvanceBacklog>('datos_avance_general', undefined, mockup ?? (() => ({}) as AvanceBacklog)),

  /** Notificaciones del usuario actual (más reciente primero, #116). */
  obtenerNotificaciones: (mockup?: () => Notificacion[]) =>
    llamar<Notificacion[]>('obtener_notificaciones', undefined, mockup ?? (() => [])),

  /** Marca una notificación como leída en esta máquina (#116). */
  marcarLeida: (notificacionId: string, mockup?: () => void) =>
    llamar<void>('marcar_leida', { notificacionId }, mockup ?? (() => undefined)),

  estadoAvisos: () => llamar<EstadoAvisos>('estado_avisos', undefined, () => avisosDeEjemplo),
  guardarAvisos: (preferencias: PreferenciasAvisos) =>
    llamar<EstadoAvisos>('guardar_avisos', { preferencias }, () => (avisosDeEjemplo = { ...avisosDeEjemplo, preferencias })),
  probarAviso: () => llamar<void>('probar_aviso', undefined, () => undefined),
  /** A dónde lleva el aviso en el que se hizo clic; se entrega una sola vez. */
  tomarDestinoAviso: () => llamar<string | null>('tomar_destino_aviso', undefined, () => null),
  alAbrirAviso: async (alAbrir: () => void): Promise<() => void> => {
    if (!enTauri()) return () => undefined;
    const { listen } = await import('@tauri-apps/api/event');
    return listen('abrir-aviso', alAbrir);
  },

  /** Vuelve a marcar una notificación como no leída en esta máquina (#116). */
  desmarcarLeida: (notificacionId: string, mockup?: () => void) =>
    llamar<void>('desmarcar_leida', { notificacionId }, mockup ?? (() => undefined)),

  /** Marca todas las notificaciones pendientes del usuario actual como leídas (#116). */
  marcarTodasLeidas: (mockup?: () => number) =>
    llamar<number>('marcar_todas_leidas', undefined, mockup ?? (() => 0)),

  /** Quita una notificación de tu campana, en esta máquina. */
  eliminarNotificacion: (notificacionId: string) =>
    llamar<void>('eliminar_notificacion', { notificacionId }, () => undefined),

  /** Quita de tu campana todas las leídas, en esta máquina. */
  eliminarNotificacionesLeidas: () => llamar<number>('eliminar_notificaciones_leidas', undefined, () => 0),

  /** Envía un mensaje manual (máx. 500 caracteres) a un compañero como notificación (#118). */
  enviarMensaje: (para: string, texto: string, mockup?: () => Notificacion) =>
    llamar<Notificacion>(
      'enviar_mensaje',
      { para, texto },
      mockup ?? (() => ({}) as Notificacion),
    ),

  /** Reporta un problema de base de datos a los Administradores (Líder y Desarrollador, #118). */
  solicitarAccionBd: (motivo: string, mockup?: () => Notificacion[]) =>
    llamar<Notificacion[]>(
      'solicitar_accion_bd',
      { motivo },
      mockup ?? (() => []),
    ),

  /** Estado completo de chat del usuario actual (#119). */
  obtenerChat: (mockup?: () => EstadoChat) =>
    llamar<EstadoChat>(
      'obtener_chat',
      undefined,
      mockup ??
        (() => ({
          grupos: [],
          mensajes: [],
          conversaciones_sin_leer: [],
          eliminados: {},
          silenciados: {},
          fijados: [],
          reacciones: [],
        })),
    ),

  /** Conversaciones con mensajes sin leer para el badge del menú (#119). */
  conversacionesSinLeer: (mockup?: () => string[]) =>
    llamar<string[]>('conversaciones_sin_leer', undefined, mockup ?? (() => [])),

  /** Envía un mensaje a `grupo`, grupo creado o privado (#119). */
  enviarChat: (para: string, texto: string, menciones: string[] = [], respondeA: string | null = null, mockup?: () => Mensaje) =>
    llamar<Mensaje>('enviar_chat', { para, texto, menciones, respondeA }, mockup ?? (() => ({}) as Mensaje)),

  /** Crea un grupo de chat incluyendo al creador (#119). */
  crearGrupoChat: (nombre: string, miembros: string[], mockup?: () => GrupoChat) =>
    llamar<GrupoChat>(
      'crear_grupo_chat',
      { nombre, miembros },
      mockup ?? (() => ({}) as GrupoChat),
    ),

  /** Marca como leídos los mensajes de una conversación en esta máquina (#119). */
  marcarChatLeido: (conversacion: string, mockup?: () => number) =>
    llamar<number>('marcar_chat_leido', { conversacion }, mockup ?? (() => 0)),

  /** Oculta localmente una conversación dejando visibles futuros mensajes (#119). */
  eliminarChat: (conversacion: string, mockup?: () => void) =>
    llamar<void>('eliminar_chat', { conversacion }, mockup ?? (() => undefined)),

  /** Silencia una conversación en esta máquina: 1 u 8 horas, o siempre con `null` (#336). */
  silenciarChat: (conversacion: string, horas: number | null) =>
    llamar<void>('silenciar_chat', { conversacion, horas }, () => undefined),

  quitarSilencioChat: (conversacion: string) =>
    llamar<void>('quitar_silencio_chat', { conversacion }, () => undefined),

  /** Fija o quita un mensaje para toda la conversación (#336). */
  fijarMensajeChat: (mensajeId: string, fijado: boolean) =>
    llamar<void>('fijar_mensaje_chat', { mensajeId, fijado }, () => undefined),

  /** Pone o quita una reacción propia (#336). */
  reaccionarChat: (mensajeId: string, emoji: string, activa: boolean) =>
    llamar<void>('reaccionar_chat', { mensajeId, emoji, activa }, () => undefined),

  salirGrupoChat: (grupo: string) => llamar<void>('salir_grupo_chat', { grupo }, () => undefined),

  agregarAGrupoChat: (grupo: string, miembros: string[]) =>
    llamar<GrupoChat>('agregar_a_grupo_chat', { grupo, miembros }, () => ({}) as GrupoChat),

  /** Documentos del proyecto en Storage (#242). */
  listarDocumentos: (mockup?: () => Documento[]) =>
    llamar<Documento[]>('listar_documentos', undefined, mockup ?? (() => [])),

  /** Sube archivos locales al proyecto (Líder/Admin publicado; resto pendiente, #120). */
  subirDocumentos: (archivos: string[], mockup?: () => Documento[]) =>
    llamar<Documento[]>('subir_documentos', { archivos }, mockup ?? (() => [])),

  /** Aprueba un documento pendiente (solo Líder o Administrador, #120). */
  aprobarDocumento: (id: string, mockup?: () => Documento) =>
    llamar<Documento>('aprobar_documento', { id }, mockup ?? (() => ({}) as Documento)),

  /** Elimina un documento del proyecto y su archivo compartido (Líder o Administrador, #120). */
  eliminarDocumento: (id: string, mockup?: () => Documento) =>
    llamar<Documento>('eliminar_documento', { id }, mockup ?? (() => ({}) as Documento)),

  /** Abre un documento con la aplicación predeterminada del sistema en esta máquina (#120). */
  abrirDocumento: (id: string, mockup?: () => void) =>
    llamar<void>('abrir_documento', { id }, mockup ?? (() => undefined)),

  /** Nombre e imagen (`data:image/png;base64,…`) del proyecto abierto; todos los roles (#127). */
  obtenerConfiguracionProyecto: (mockup?: () => ConfiguracionProyecto) =>
    llamar<ConfiguracionProyecto>(
      'obtener_configuracion_proyecto',
      undefined,
      mockup ?? (() => ({ nombre: null, imagen: null }))
    ),

  /** Cambia el nombre del proyecto en BranchBoard, no el del repositorio de Unity VC (solo Administrador, #127). */
  renombrarProyecto: (nombre: string, mockup: () => AjusteProyecto) =>
    llamar<AjusteProyecto>('renombrar_proyecto', { nombre }, mockup),

  /** Crea o cambia un ajuste clave/valor del proyecto entero (solo Administrador, #127). */
  actualizarConfiguracionProyecto: (clave: string, valor: string, mockup: () => AjusteProyecto) =>
    llamar<AjusteProyecto>('actualizar_configuracion_proyecto', { clave, valor }, mockup),

  /**
   * Pone la imagen de `ruta` (PNG, JPG o WebP, máx. 5 MB) como imagen del proyecto, recortada a
   * 256×256. Devuelve la imagen nueva como `data:` URL (solo Administrador, #127).
   */
  subirImagenProyecto: (ruta: string, mockup: () => string) =>
    llamar<string>('subir_imagen_proyecto', { ruta }, mockup),

  /** La base en uso y sus copias, de la más reciente a la más antigua (solo Administrador). */
  listarBackups: () =>
    llamar<ListaBackups>('listar_backups', undefined, () => ({ actual: { id: 'actual', fecha: '', tamano: '' }, copias: [] })),

  /** Guarda la base actual como otra copia y pone la elegida. Falla si el proyecto está en el servidor. */
  restaurarBackup: (nombre: string) =>
    llamar<Backup>('restaurar_backup', { nombre }, () => {
      throw new ErrorBackend('validacion', 'Solo en la app de escritorio');
    }),

  /** Guarda la huella vista de un panel para este usuario en esta máquina (#121). */
  marcarVisto: (panel: string, huella: string, mockup?: () => void) =>
    llamar<void>('marcar_visto', { panel, huella }, mockup ?? (() => undefined)),

  /** Devuelve las huellas vistas guardadas `{ panel: huella }` del usuario actual (#121). */
  obtenerVistos: (mockup?: () => Record<string, string>) =>
    llamar<Record<string, string>>('obtener_vistos', undefined, mockup ?? (() => ({}))),

  /** Consulta si `warp-cli` está instalado y si la VPN está conectada (#122). */
  estadoWarp: (mockup?: () => EstadoWarp) =>
    llamar<EstadoWarp>(
      'estado_warp',
      undefined,
      mockup ??
        (() => ({
          instalado: true,
          conectado: true,
          conectando: false,
          estado: 'conectado',
          detalle: null,
        })),
    ),

  /** Conecta o desconecta Cloudflare WARP (`warp-cli connect` / `disconnect`, #122). */
  alternarWarp: (mockup?: () => EstadoWarp) =>
    llamar<EstadoWarp>(
      'alternar_warp',
      undefined,
      mockup ??
        (() => ({
          instalado: true,
          conectado: false,
          conectando: false,
          estado: 'desconectado',
          detalle: null,
        })),
    ),

  /** Instala Cloudflare WARP vía `winget` o abre la descarga oficial si falla (#122). */
  instalarWarp: (mockup?: () => ResultadoInstalacionWarp) =>
    llamar<ResultadoInstalacionWarp>(
      'instalar_warp',
      undefined,
      mockup ??
        (() => ({
          instalado_ahora: false,
          abrio_descarga: false,
          estado: {
            instalado: true,
            conectado: false,
            conectando: false,
            estado: 'desconectado',
            detalle: null,
          },
          mensaje: 'Cloudflare WARP ya está instalado.',
        })),
    ),

  /** Consulta si `cm` (Unity Version Control) está disponible en este equipo (#123). */
  estadoCm: (mockup?: () => EstadoCm) =>
    llamar<EstadoCm>(
      'estado_cm',
      undefined,
      mockup ?? (() => ({ instalado: true, ruta: null })),
    ),

  /** Instala Unity Version Control con `winget` o abre la descarga oficial si falla (#123). */
  instalarCm: (mockup?: () => ResultadoInstalacionCm) =>
    llamar<ResultadoInstalacionCm>(
      'instalar_cm',
      undefined,
      mockup ??
        (() => ({
          instalado_ahora: false,
          abrio_descarga: false,
          estado: { instalado: true, ruta: null },
          mensaje: 'Unity Version Control ya está instalado.',
        })),
    ),

  /** Consulta `cm whoami` sin abrir el asistente gráfico (#124). */
  sesionUnityVc: (mockup?: () => EstadoSesionUnityVc) =>
    llamar<EstadoSesionUnityVc>(
      'sesion_unity_vc',
      undefined,
      mockup ?? (() => ({ activa: true, email: null, abrio_asistente: false })),
    ),

  /** Lanza `plastic.exe --configure` si falta sesión (o si `forzar`) y relee `cm whoami` (#124). */
  iniciarSesionUnityVc: (forzar = false, mockup?: () => EstadoSesionUnityVc) =>
    llamar<EstadoSesionUnityVc>(
      'iniciar_sesion_unity_vc',
      { forzar },
      mockup ?? (() => ({ activa: true, email: null, abrio_asistente: false })),
    ),

  /** Reintenta sesión/PAT y, si falla, abre `plastic.exe --configure` para crear un PAT nuevo (#124). */
  reconectarUnityVc: (org?: string | null, mockup?: () => ResultadoReconexionUnityVc) =>
    llamar<ResultadoReconexionUnityVc>(
      'reconectar_unity_vc',
      { org: org ?? null },
      mockup ??
        (() => ({
          email: '',
          reconectado: true,
          abrio_asistente: false,
          mensaje: 'Conexión con Unity VC verificada.',
        })),
    ),

  /** Revoca los PAT de BranchBoard en Unity VC, limpia credenciales locales y cierra el proyecto (#124). */
  cerrarSesionUnityVc: (mockup?: () => number) =>
    llamar<number>('cerrar_sesion_unity_vc', undefined, mockup ?? (() => 0)),

  // ───────── Cuenta de BranchBoard (Supabase Auth, #236) ─────────
  // La sesión queda en el llavero del sistema; aquí solo llegan nombre, apellido y correo.
  // En el navegador (mockup) las cuentas viven en memoria y se pierden al recargar.

  /** Crea la cuenta y deja la sesión iniciada (sin confirmación de correo). */
  registrarCuenta: (datos: Cuenta & { clave: string }) =>
    llamar<Cuenta>('registrar_cuenta', { ...datos }, () => {
      const correo = datos.correo.trim().toLowerCase();
      if (cuentasMockup.has(correo)) {
        throw new ErrorBackend('validacion', 'Ya existe una cuenta con ese correo. Inicia sesión.');
      }
      const cuenta = { nombre: datos.nombre.trim(), apellido: datos.apellido.trim(), correo };
      cuentasMockup.set(correo, { cuenta, clave: datos.clave });
      return cuenta;
    }),

  iniciarSesionBranchBoard: (correo: string, clave: string) =>
    llamar<Cuenta>('iniciar_sesion_branchboard', { correo, clave }, () => {
      const c = cuentasMockup.get(correo.trim().toLowerCase());
      if (!c || c.clave !== clave) throw new ErrorBackend('validacion', 'Correo o contraseña incorrectos.');
      return c.cuenta;
    }),

  /** La cuenta con sesión guardada en este equipo (sin red), o `null`. */
  sesionBranchBoard: () => llamar<Cuenta | null>('sesion_branchboard', undefined, () => null),

  cerrarSesionBranchBoard: () => llamar<void>('cerrar_sesion_branchboard', undefined, () => undefined),

  /** Workspaces locales de Unity VC con su marca local de BranchBoard (#125). */
  listarWorkspacesLocales: (mockup?: () => WorkspaceUnityVC[]) =>
    llamar<WorkspaceUnityVC[]>('listar_workspaces_locales', undefined, mockup ?? (() => [])),

  /** "Tus proyectos": workspaces locales que ya tienen base de BranchBoard (#125). */
  listarTusProyectos: (mockup?: () => WorkspaceUnityVC[]) =>
    llamar<WorkspaceUnityVC[]>('listar_tus_proyectos', undefined, mockup ?? (() => [])),

  /** Proyectos accesibles en Unity VC Cloud (`cm repo list`) con etiqueta "Con tareas" (#125). */
  listarProyectosServidor: (mockup?: () => ProyectoServidor[]) =>
    llamar<ProyectoServidor[]>('listar_proyectos_servidor', undefined, mockup ?? (() => [])),

  /** Proyectos del servidor de BranchBoard de los que la cuenta es miembro, con su rol (#240). */
  listarProyectosDelServidor: (mockup?: () => ProyectoDeLaCuenta[]) =>
    llamar<ProyectoDeLaCuenta[]>('listar_proyectos_del_servidor', undefined, mockup ?? (() => [])),

  /** Vincula el proyecto abierto con el servidor (#240). La app ya lo intenta al entrar; sirve para reintentar. */
  vincularProyectoServidor: (mockup?: () => VinculoServidor) =>
    llamar<VinculoServidor>(
      'vincular_proyecto_servidor',
      undefined,
      mockup ?? (() => ({ estado: 'no_es_miembro' }))
    ),

  /** Clona un proyecto de Unity VC Cloud (`cm workspace create` + `cm update`) en `carpeta` (#125). */
  /** `carpeta`: dónde crearlo; `nombreCarpeta`: nombre de la carpeta nueva (por defecto, el del proyecto). */
  clonarProyecto: (repo: string, carpeta: string, nombreCarpeta?: string, mockup?: () => WorkspaceUnityVC) =>
    llamar<WorkspaceUnityVC>(
      'clonar_proyecto',
      { repo, carpeta, nombreCarpeta },
      mockup ?? (() => ({ nombre: '', repo, ruta: carpeta, tiene_db_branchboard: false })),
    ),

  /** Crea un proyecto nuevo en Unity VC Cloud (`cm repo create` + `cm workspace create`, #126). */
  crearProyecto: (
    nombre: string,
    carpeta: string,
    proyectoUnity?: string,
    org?: string,
    mockup?: () => ResultadoProyectoNuevo,
  ) =>
    llamar<ResultadoProyectoNuevo>(
      'crear_proyecto',
      { nombre, carpeta, proyectoUnity, org },
      mockup ??
        (() => ({
          workspace: {
            nombre,
            repo: `${proyectoUnity ? `${proyectoUnity}/` : ''}${nombre}@MIGUELMEZA`,
            ruta: `${carpeta.replace(/\\$/, '')}\\${nombre}`,
            tiene_db_branchboard: true,
          },
          entrada: {
            estado: 'dentro',
            email: '',
            rol: 'Administrador',
            rol_verificado: true,
            proyecto: nombre,
            configurado_ahora: true,
            vistos: {},
          },
        })),
    ),

  /** Configura BranchBoard en un workspace local de Unity VC sin base previa (#126). */
  traerProyecto: (carpeta: string, mockup?: () => ResultadoProyectoNuevo) =>
    llamar<ResultadoProyectoNuevo>(
      'traer_proyecto',
      { carpeta },
      mockup ??
        (() => ({
          workspace: { nombre: '', repo: '', ruta: carpeta, tiene_db_branchboard: true },
          entrada: {
            estado: 'dentro',
            email: '',
            rol: 'Administrador',
            rol_verificado: true,
            proyecto: '',
            configurado_ahora: true,
            vistos: {},
          },
        })),
    ),

  /**
   * Abre en el navegador la página de proyectos de la organización en el Unity Cloud Dashboard,
   * para crear ahí un proyecto padre nuevo (`cm` no puede, #205). Responde la URL abierta. En el
   * navegador abre la portada del Dashboard en otra pestaña.
   */
  abrirUnityCloud: (org?: string) =>
    llamar<string>('abrir_unity_cloud', { org: org ?? null }, () => {
      const url = 'https://cloud.unity.com/home';
      window.open(url, '_blank', 'noopener');
      return url;
    }),

  /** Escucha el progreso incremental del clonado (`clonado-progreso`, #125). */
  alProgresoClonado: (fn: (p: ProgresoClonado) => void): Promise<() => void> =>
    enTauri()
      ? listen<ProgresoClonado>('clonado-progreso', (e) => fn(e.payload))
      : Promise.resolve(() => {}),

  /** Versión instalada de la app. */
  versionActual: async (): Promise<string> => (enTauri() ? getVersion() : VERSION_MOCKUP),

  /** Revisa si hay una versión nueva. En el mockup siempre responde "al día". */
  buscarActualizacion: () =>
    llamar<InfoActualizacion>('buscar_actualizacion', undefined, () => ({
      version_actual: VERSION_MOCKUP,
      version_nueva: null,
      notas: null,
    })),

  /** Descarga e instala la versión nueva; la app se reinicia sola al terminar. */
  instalarActualizacion: async (alAvanzar: (p: ProgresoActualizacion) => void): Promise<void> => {
    if (!enTauri()) return;
    const dejarDeEscuchar = await listen<ProgresoActualizacion>('actualizacion-progreso', (e) => alAvanzar(e.payload));
    try {
      await llamar<void>('instalar_actualizacion', undefined, () => undefined);
    } finally {
      dejarDeEscuchar();
    }
  },
};
