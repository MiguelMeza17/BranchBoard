import type { DestinoProyecto } from './ultimoProyecto';

/**
 * Proyectos que la persona ocultó de "Tus proyectos" (menú del proyecto). Solo una lista local por
 * cuenta: el proyecto no se borra, sigue en "Cargar proyecto" y vuelve a la lista al abrirlo.
 */
const clave = (correo: string) => `branchboard.proyectosOcultos.v1:${correo.trim().toLowerCase()}`;

/** Identificador estable de un proyecto: la carpeta (Unity VC o local) o el id del servidor. */
export function idProyecto(destino: DestinoProyecto): string {
  return destino.tipo === 'servidor'
    ? `servidor:${destino.id}`
    : `${destino.tipo}:${destino.ruta.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase()}`;
}

export function leerOcultos(correo: string): string[] {
  try {
    const valor: unknown = JSON.parse(localStorage.getItem(clave(correo)) ?? '[]');
    return Array.isArray(valor) ? valor.filter((v): v is string => typeof v === 'string') : [];
  } catch {
    return [];
  }
}

function guardar(correo: string, ids: string[]) {
  if (!correo.trim()) return;
  try {
    localStorage.setItem(clave(correo), JSON.stringify(ids));
  } catch {
    // Sin almacenamiento la lista solo dura la sesión.
  }
}

export function ocultarProyecto(correo: string, id: string): string[] {
  const ids = [...new Set([...leerOcultos(correo), id])];
  guardar(correo, ids);
  return ids;
}

export function mostrarProyecto(correo: string, id: string): string[] {
  const ids = leerOcultos(correo).filter((x) => x !== id);
  guardar(correo, ids);
  return ids;
}
