import type { Commit, Rol, Tarea, Usuario } from '../types';

// Central permission helpers — mirror of SEGURIDAD.md matrix.
// The real backend must re-check these; here they only drive what the UI shows.

export const esLiderOAdmin = (rol: Rol) => rol === 'Administrador' || rol === 'Líder';

export const puedeEliminarProyecto = (rol: Rol) => rol === 'Administrador';
export const puedeRestaurarBackup = (rol: Rol) => rol === 'Administrador';
export const puedeReportarBd = (rol: Rol) => rol === 'Líder' || rol === 'Desarrollador';
// Roles a los que `actor` puede cambiar a `objetivo` (vacío = no puede cambiarlo). El Administrador
// da cualquier rol, también Administrador (puede haber varios, #241); el servidor no deja degradar ni
// quitar al último. El Líder solo mueve entre Desarrollador, Tester y Colaborador externo.
const ROLES_BASE: Rol[] = ['Desarrollador', 'Tester', 'Colaborador externo'];
export function rolesAsignablesA(actor: Rol, objetivo: Rol): Rol[] {
  if (actor === 'Administrador') return ['Administrador', 'Líder', ...ROLES_BASE];
  if (actor === 'Líder') return ROLES_BASE.includes(objetivo) ? ROLES_BASE : [];
  return [];
}
export const puedeAsignarRevision = (rol: Rol) => rol === 'Administrador';
export const puedeAutoasignarseRevision = (rol: Rol) => esLiderOAdmin(rol);
export const puedeAprobarPendientes = (rol: Rol) => esLiderOAdmin(rol);
export const puedeEliminarTareas = (rol: Rol) => esLiderOAdmin(rol);
/** Motivo del bloqueo del botón; el backend vuelve a comprobarlo. */
export function motivoNoEliminarTarea(actor: Usuario, tarea: Tarea, tareas: Tarea[]): string | undefined {
  if (tarea.eliminada) return 'Esta tarea ya está en la Papelera';
  if (esLiderOAdmin(actor.rol)) return undefined;
  const propio = (t: Tarea) => t.creado_por.trim().toLowerCase() === actor.email.trim().toLowerCase();
  if (!propio(tarea)) return 'Solo puedes eliminar las tareas que creaste. Los líderes y administradores pueden eliminar cualquier tarea.';
  const pendientes = [tarea.id];
  const vistos = new Set<string>();
  while (pendientes.length) {
    const id = pendientes.pop()!;
    if (vistos.has(id)) continue;
    vistos.add(id);
    for (const hija of tareas.filter(t => t.tarea_padre_id === id && !t.eliminada && t.estado !== 'terminada')) {
      if (!propio(hija)) return 'Esta tarea contiene subtareas creadas por otra persona. Pide a un líder o administrador que la elimine.';
      pendientes.push(hija.id);
    }
  }
  return undefined;
}
/** Líder y Administrador, cualquiera; los demás, lo que crearon si no arrastra nada de otra persona (#333). */
export function puedeEliminarDefinitivo(actor: Usuario, tarea: Tarea, tareas: Tarea[]): boolean {
  if (esLiderOAdmin(actor.rol)) return true;
  return (
    tarea.creado_por === actor.email &&
    tareas.filter((t) => t.eliminada && t.tarea_padre_id === tarea.id).every((t) => puedeEliminarDefinitivo(actor, t, tareas))
  );
}
export function motivoNoDescartarPendientes(actor: Usuario, tarea: Tarea, tareas: Tarea[], ramaWorkspace: string | null): string | undefined {
  if (tarea.eliminada || tarea.estado === 'terminada') return 'La tarea no está activa';
  const duena = !tarea.rama_asociada && tarea.tipo === 'Sin definir' ? tareas.find(t => t.id === tarea.tarea_padre_id) : tarea;
  if (!duena?.rama_asociada) return 'La tarea no tiene rama';
  if (duena.eliminada || duena.estado === 'terminada') return 'La tarea de esta rama no está activa';
  if (!esLiderOAdmin(actor.rol) && duena.asignado_a?.trim().toLowerCase() !== actor.email.trim().toLowerCase()) {
    return 'Solo la persona responsable de esta rama, un líder o un administrador pueden descartar sus cambios locales';
  }
  if (ramaWorkspace?.toLowerCase() !== duena.rama_asociada.toLowerCase()) return 'Solo puedes descartar cambios si tu carpeta del proyecto está en esta rama';
  return undefined;
}
export function motivoNoEliminarCheckin(actor: Usuario, commit: Commit, lista: Commit[], tarea: Tarea): string | undefined {
  if (tarea.eliminada) return 'La tarea está en la Papelera';
  if (!esLiderOAdmin(actor.rol) && commit.autor.trim().toLowerCase() !== actor.email.trim().toLowerCase()) {
    return 'Solo el autor del envío, un administrador o un líder pueden eliminarlo';
  }
  if (!/^[1-9]\d*$/.test(commit.hash)) return 'El número de envío no es válido';
  if (lista.some(c => c.tarea_id === commit.tarea_id && /^[1-9]\d*$/.test(c.hash) && BigInt(c.hash) > BigInt(commit.hash))) {
    return 'Primero elimina los envíos posteriores de esta rama';
  }
  return undefined;
}
export const puedeAutorizarRevisionGrande = (rol: Rol) => esLiderOAdmin(rol);
export const puedeCrearTareaDirecta = (rol: Rol) => esLiderOAdmin(rol);
export const puedeMergearDirecto = (rol: Rol) => esLiderOAdmin(rol);
export const puedeCrearUsuarios = (rol: Rol) => esLiderOAdmin(rol);

// Colaborador externo: solo desarrolla tareas individuales — ni tareas grandes (con subtareas) ni
// subtareas (hijas de otra tarea). Los demás roles pueden tomar cualquiera.
export const esTareaIndividual = (t: Tarea, tareas: Tarea[]) =>
  !t.tarea_padre_id && !tareas.some((x) => x.tarea_padre_id === t.id && !x.eliminada);
export const puedeTomarTarea = (rol: Rol, t: Tarea, tareas: Tarea[]) =>
  rol !== 'Colaborador externo' || esTareaIndividual(t, tareas);

// Ver todas las tareas en tableros principales (Scrum/Lista/Resumen/Avance).
// Desarrollador solo ve las suyas; Admin/Líder/Tester ven todo.
export const veTodasLasTareas = (rol: Rol) => rol !== 'Desarrollador';

export function tareaVisibleEnTableroPrincipal(tarea: Tarea, user: Usuario): boolean {
  if (veTodasLasTareas(user.rol)) return true;
  // Desarrollador: solo las que creó o le fueron asignadas
  return tarea.creado_por === user.email || tarea.asignado_a === user.email;
}

// ¿Puede eliminar a este usuario?
export function puedeEliminarUsuario(actor: Rol, objetivo: Rol): boolean {
  if (actor === 'Administrador') return true;
  if (actor === 'Líder') return objetivo === 'Desarrollador' || objetivo === 'Colaborador externo';
  return false;
}
