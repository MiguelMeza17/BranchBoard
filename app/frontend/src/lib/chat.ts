import { useEffect, useState } from 'react';
import { CHAT_GRUPO, type GrupoChat, type Mensaje, type ReaccionChat, type Usuario } from '../types';

/** Las reacciones disponibles: las mismas de `EMOJIS` en `chat.rs`. */
export const EMOJIS_CHAT = ['👍', '❤️', '😂', '🎉', '👀', '✅'];

/** Conversación → hasta cuándo está en silencio (`null` = siempre). */
export type Silenciados = Record<string, string | null>;

export const nombreCompleto = (u: Usuario) => `${u.nombre} ${u.apellido}`.trim();

/** La conversación de un mensaje tal como la nombra `yo` (la de la ruta `/chat/:id`). */
export const conversacionDe = (m: Mensaje, yo: string) => (m.para === yo ? m.de : m.para);

export function estaSilenciada(silenciados: Silenciados, conversacion: string, ahora: string) {
  const hasta = silenciados[conversacion];
  return hasta === null || (hasta !== undefined && hasta > ahora);
}

export const sinLeerDe = (mensajes: Mensaje[], yo: string) => mensajes.filter((m) => m.de !== yo && !m.leidoPor.includes(yo));

export const meMencionan = (m: Mensaje, yo: string) => !!m.menciones?.includes(yo);

/** El número del menú: conversaciones con algo sin leer; una en silencio solo cuenta si te mencionan. */
export function conversacionesSinLeer(datos: {
  mensajes: Mensaje[];
  grupos: GrupoChat[];
  eliminados: Record<string, string>;
  silenciados: Silenciados;
  yo: string;
  ahora: string;
}) {
  const { mensajes, grupos, eliminados, silenciados, yo, ahora } = datos;
  const cuentan = new Set<string>();
  for (const m of sinLeerDe(mensajes, yo)) {
    const conversacion = conversacionDe(m, yo);
    const mia = m.para === yo || m.para === CHAT_GRUPO || grupos.some((g) => g.id === m.para && g.miembros.includes(yo));
    if (!mia || m.fecha <= (eliminados[conversacion] ?? '')) continue;
    if (estaSilenciada(silenciados, conversacion, ahora) && !meMencionan(m, yo)) continue;
    cuentan.add(conversacion);
  }
  return cuentan.size;
}

const simple = (s: string) => s.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

/** Lo que se está escribiendo después de una @ justo antes del cursor, o `null`. */
export function mencionAbierta(texto: string, cursor: number): { inicio: number; filtro: string } | null {
  // Hasta dos palabras: nombre y apellido.
  const m = /(?:^|\s)@([^\s@]*(?: [^\s@]*)?)$/.exec(texto.slice(0, cursor));
  return m ? { inicio: cursor - m[1].length - 1, filtro: m[1] } : null;
}

export function filtrarPersonas(personas: Usuario[], filtro: string) {
  const f = simple(filtro);
  return personas.filter((u) => simple(nombreCompleto(u)).startsWith(f) || (!!f && simple(u.apellido).startsWith(f)));
}

export type ParteTexto = { tipo: 'texto' | 'mencion' | 'tarea'; texto: string };

const escapar = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

/** Separa las menciones (`@Nombre Apellido` de quienes se mencionó) y los ids de tareas que existen. */
export function partesDeTexto(texto: string, nombres: string[], existeTarea: (id: string) => boolean): ParteTexto[] {
  const opciones = [...nombres].filter(Boolean).sort((a, b) => b.length - a.length).map((n) => `@${escapar(n)}(?![\\p{L}\\p{N}])`);
  const patron = new RegExp([...opciones, '(?<![\\p{L}\\p{N}_-])T-\\d+(?:-\\d+)*(?![\\p{L}\\p{N}_]|-[\\p{L}\\p{N}])'].join('|'), 'gu');
  const partes: ParteTexto[] = [];
  let desde = 0;
  for (const m of texto.matchAll(patron)) {
    const tipo = m[0].startsWith('@') ? 'mencion' : 'tarea';
    if (tipo === 'tarea' && !existeTarea(m[0])) continue;
    if (m.index > desde) partes.push({ tipo: 'texto', texto: texto.slice(desde, m.index) });
    partes.push({ tipo, texto: m[0] });
    desde = m.index + m[0].length;
  }
  if (desde < texto.length) partes.push({ tipo: 'texto', texto: texto.slice(desde) });
  return partes;
}

/** Reacciones de un mensaje juntas por emoji, siempre en el mismo orden. */
export function agruparReacciones(reacciones: ReaccionChat[]) {
  return EMOJIS_CHAT.map((emoji) => ({ emoji, quienes: reacciones.filter((r) => r.emoji === emoji).map((r) => r.usuario) })).filter(
    (g) => g.quienes.length > 0
  );
}

/** La hora actual; se actualiza cuando vence el próximo silencio para volver a contar esa conversación. */
export function useAhoraSilencios(silenciados: Silenciados) {
  const [, repintar] = useState(0);
  const ahora = new Date().toISOString();
  const proximo = Object.values(silenciados)
    .filter((h): h is string => !!h && h > ahora)
    .sort()[0];
  useEffect(() => {
    if (!proximo) return;
    const t = window.setTimeout(() => repintar((n) => n + 1), new Date(proximo).getTime() - Date.now() + 50);
    return () => window.clearTimeout(t);
  }, [proximo]);
  return ahora;
}
