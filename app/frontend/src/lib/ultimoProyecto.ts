/** Solo una referencia local por cuenta: nunca datos, roles ni credenciales. */
export type DestinoProyecto =
  | { tipo: 'local' | 'unity'; ruta: string }
  | { tipo: 'servidor'; id: string };

const clave = (correo: string) => `branchboard.ultimoProyecto.v1:${correo.trim().toLowerCase()}`;

export function leerUltimoProyecto(correo: string): DestinoProyecto | null {
  try {
    const valor: unknown = JSON.parse(localStorage.getItem(clave(correo)) ?? 'null');
    if (!valor || typeof valor !== 'object') return null;
    const d = valor as Record<string, unknown>;
    if ((d.tipo === 'local' || d.tipo === 'unity') && typeof d.ruta === 'string' && d.ruta.trim()) {
      return { tipo: d.tipo, ruta: d.ruta };
    }
    if (d.tipo === 'servidor' && typeof d.id === 'string' && d.id.trim()) return { tipo: d.tipo, id: d.id };
  } catch {
    // Almacenamiento no disponible o referencia dañada: se puede elegir otro proyecto.
  }
  return null;
}

/** Al cerrar un proyecto a propósito, la app ya no lo reabre al iniciar. */
export function olvidarUltimoProyecto(correo: string) {
  if (!correo.trim()) return;
  try {
    localStorage.removeItem(clave(correo));
  } catch {
    // Sin almacenamiento no hay nada que olvidar.
  }
}

export function guardarUltimoProyecto(correo: string, destino: DestinoProyecto) {
  if (!correo.trim()) return;
  try {
    localStorage.setItem(clave(correo), JSON.stringify(destino));
  } catch {
    // No impide trabajar si el almacenamiento está lleno o deshabilitado.
  }
}
