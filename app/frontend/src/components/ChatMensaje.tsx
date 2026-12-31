import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useNavigate } from 'react-router-dom';
import { useStore } from '../store/useStore';
import type { Mensaje, Tarea, Usuario } from '../types';
import { agruparReacciones, EMOJIS_CHAT, meMencionan, nombreCompleto, partesDeTexto } from '../lib/chat';
import { avatarColor } from '../lib/ui';
import { Icono } from './Icono';

const hora = (iso: string) => new Date(iso).toLocaleTimeString('es-CO', { hour: '2-digit', minute: '2-digit' });

/** El texto con las menciones resaltadas y los ids de tareas (T-104) como enlace a la tarea. */
function TextoMensaje({ m, mio, yo, usuarios, tareas }: { m: Mensaje; mio: boolean; yo: string; usuarios: Usuario[]; tareas: Map<string, Tarea> }) {
  const navigate = useNavigate();
  const mencionados = usuarios.filter((u) => m.menciones?.includes(u.email));
  const partes = partesDeTexto(m.texto, mencionados.map(nombreCompleto), (id) => tareas.has(id));
  return (
    <>
      {partes.map((p, i) => {
        if (p.tipo === 'texto') return p.texto;
        if (p.tipo === 'mencion') {
          const soyYo = mencionados.some((u) => u.email === yo && p.texto === `@${nombreCompleto(u)}`);
          return (
            <span
              key={i}
              className={`rounded px-0.5 font-semibold ${mio ? 'bg-white/20' : soyYo ? 'bg-amber-500/20 text-amber-300' : 'bg-primary-soft text-primary'}`}
            >
              {p.texto}
            </span>
          );
        }
        const tarea = tareas.get(p.texto)!;
        return (
          <button
            key={i}
            type="button"
            title={tarea.titulo}
            className={`font-medium underline underline-offset-2 ${mio ? 'text-white' : 'text-primary'}`}
            onClick={() => navigate(tarea.pendiente_aprobacion ? '/pendientes' : '/scrum', { state: { focusTareaId: tarea.id } })}
          >
            {p.texto}
          </button>
        );
      })}
    </>
  );
}

/** Botón ⋯ de un mensaje: reacciones, responder y fijar. Se ve al pasar el mouse, con el teclado y siempre en ventana delgada. */
function AccionesMensaje({
  misEmojis,
  fijado,
  onReaccionar,
  onResponder,
  onFijar,
}: {
  misEmojis: string[];
  fijado: boolean;
  onReaccionar: (emoji: string) => void;
  onResponder: () => void;
  onFijar: () => void;
}) {
  const [lugar, setLugar] = useState<string | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  const boton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!lugar) return;
    const fuera = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setLugar(null);
    };
    const tecla = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      setLugar(null);
      boton.current?.focus();
    };
    document.addEventListener('mousedown', fuera);
    document.addEventListener('keydown', tecla);
    return () => {
      document.removeEventListener('mousedown', fuera);
      document.removeEventListener('keydown', tecla);
    };
  }, [lugar]);

  const abrir = () => {
    if (lugar) return setLugar(null);
    // Hacia donde haya sitio: la lista de mensajes recorta lo que se salga.
    const b = boton.current!.getBoundingClientRect();
    const caja = boton.current!.closest('section')!.getBoundingClientRect();
    const vertical = b.top > caja.top + caja.height / 2 ? 'bottom-full mb-1' : 'top-full mt-1';
    setLugar(`${vertical} ${b.left > caja.left + caja.width / 2 ? 'right-0' : 'left-0'}`);
  };
  const elegir = (accion: () => void) => () => {
    setLugar(null);
    accion();
  };
  const visible = lugar ? '' : 'md:opacity-0 md:focus-visible:opacity-100 md:group-hover/mensaje:opacity-100';
  const redondo = `h-7 w-7 shrink-0 place-items-center rounded-full text-muted transition hover:bg-surface-3 hover:text-text ${visible}`;

  return (
    <div ref={ref} className="relative flex shrink-0 items-center self-center">
      <button type="button" className={`hidden md:grid ${redondo}`} aria-label="Responder" title="Responder" onClick={onResponder}>
        <Icono nombre="responder" className="h-4 w-4" sinColor />
      </button>
      <button
        ref={boton}
        type="button"
        className={`grid ${redondo}`}
        aria-label="Opciones del mensaje"
        title="Reaccionar y más"
        aria-expanded={!!lugar}
        onClick={abrir}
      >
        ⋯
      </button>
      {lugar && (
        <div className={`absolute z-20 w-56 animate-scale-in overflow-hidden rounded-xl border border-border bg-surface-2 py-1 shadow-pop ${lugar}`}>
          <div className="flex justify-between border-b border-border px-2 pb-1">
            {EMOJIS_CHAT.map((emoji) => (
              <button
                key={emoji}
                type="button"
                aria-label={`Reaccionar con ${emoji}`}
                aria-pressed={misEmojis.includes(emoji)}
                className={`grid h-8 w-8 place-items-center rounded-lg text-base transition hover:bg-surface-3 ${misEmojis.includes(emoji) ? 'bg-primary-soft' : ''}`}
                onClick={elegir(() => onReaccionar(emoji))}
              >
                {emoji}
              </button>
            ))}
          </div>
          <button type="button" className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-text transition hover:bg-surface-3" onClick={elegir(onResponder)}>
            <Icono nombre="responder" className="h-4 w-4" sinColor /> Responder
          </button>
          <button type="button" className="flex w-full items-center gap-2 px-3 py-2 text-left text-sm text-text transition hover:bg-surface-3" onClick={elegir(onFijar)}>
            <Icono nombre="fijar" className="h-4 w-4" sinColor /> {fijado ? 'Quitar de fijados' : 'Fijar mensaje'}
          </button>
        </div>
      )}
    </div>
  );
}

export function ChatMensaje({
  m,
  yo,
  usuarios,
  tareas,
  nombreAutor,
  avatar,
  seguido,
  original,
  fijado,
  resaltado,
  onResponder,
  onIrA,
}: {
  m: Mensaje;
  yo: string;
  usuarios: Usuario[];
  tareas: Map<string, Tarea>;
  /** En los grupos, el nombre de quien escribe (solo en el primero de una racha). */
  nombreAutor?: string;
  avatar?: ReactNode;
  seguido: boolean;
  /** El mensaje al que responde, si todavía se ve. */
  original?: Mensaje;
  fijado: boolean;
  resaltado: boolean;
  onResponder: () => void;
  onIrA: (id: string) => void;
}) {
  const reacciones = useStore((s) => s.reaccionesChat);
  const reaccionar = useStore((s) => s.reaccionarChat);
  const fijar = useStore((s) => s.fijarMensajeChat);
  const mio = m.de === yo;
  const deEste = reacciones.filter((r) => r.mensaje_id === m.id);
  const grupos = agruparReacciones(deEste);
  const nombre = (email: string) => {
    const u = usuarios.find((x) => x.email === email);
    return email === yo ? 'Tú' : u ? nombreCompleto(u) : email;
  };
  const acciones = (
    <AccionesMensaje
      misEmojis={deEste.filter((r) => r.usuario === yo).map((r) => r.emoji)}
      fijado={fijado}
      onReaccionar={(emoji) => void reaccionar(m.id, emoji)}
      onResponder={onResponder}
      onFijar={() => void fijar(m.id, !fijado)}
    />
  );

  return (
    <div
      id={`chat-mensaje-${m.id}`}
      className={`group/mensaje flex items-end gap-2 rounded-lg transition-colors duration-500 ${mio ? 'justify-end' : 'justify-start'} ${seguido ? 'mt-0.5' : 'mt-2.5'} ${resaltado ? 'bg-primary-soft' : ''}`}
    >
      {avatar}
      {mio && acciones}
      <div className={`flex min-w-0 max-w-[75%] flex-col ${mio ? 'items-end' : 'items-start'}`}>
        <div
          className={`max-w-full whitespace-pre-wrap break-words px-3.5 py-2 text-sm shadow-sm ${
            mio ? 'rounded-2xl rounded-br-md bg-primary text-white' : 'rounded-2xl rounded-bl-md border bg-surface-2 text-text'
          } ${mio ? '' : meMencionan(m, yo) ? 'border-amber-500/40' : 'border-border'}`}
        >
          {nombreAutor && (
            <span className="mb-0.5 block text-xs font-semibold" style={{ color: avatarColor(m.de) }}>
              {nombreAutor}
            </span>
          )}
          {m.responde_a &&
            (original ? (
              <button
                type="button"
                title="Ir al mensaje"
                onClick={() => onIrA(original.id)}
                className={`mb-1 block w-full rounded-md border-l-2 px-2 py-1 text-left text-xs transition ${
                  mio ? 'border-white/70 bg-white/15 hover:bg-white/25' : 'border-primary bg-surface-3 hover:bg-primary-soft'
                }`}
              >
                <span className="block truncate font-semibold">{nombre(original.de)}</span>
                <span className={`line-clamp-2 ${mio ? 'text-white/80' : 'text-muted'}`}>{original.texto}</span>
              </button>
            ) : (
              <span className={`mb-1 block rounded-md border-l-2 px-2 py-1 text-xs italic ${mio ? 'border-white/70 bg-white/15' : 'border-border bg-surface-3 text-faint'}`}>
                Ese mensaje ya no está en tu chat
              </span>
            ))}
          <TextoMensaje m={m} mio={mio} yo={yo} usuarios={usuarios} tareas={tareas} />
          <span className={`ml-2 inline-block translate-y-0.5 text-[10px] ${mio ? 'text-white/70' : 'text-faint'}`}>
            {fijado && <Icono nombre="fijar" className="mr-0.5 inline-block h-3 w-3 align-[-0.15em]" sinColor title="Fijado" />}
            {hora(m.fecha)}
          </span>
        </div>
        {grupos.length > 0 && (
          <div className="mt-1 flex flex-wrap gap-1">
            {grupos.map((g) => {
              const mia = g.quienes.includes(yo);
              const quienes = g.quienes.map(nombre).join(', ');
              return (
                <button
                  key={g.emoji}
                  type="button"
                  title={quienes}
                  aria-label={`${g.emoji} ${g.quienes.length}: ${quienes}`}
                  aria-pressed={mia}
                  onClick={() => void reaccionar(m.id, g.emoji)}
                  className={`flex h-6 items-center gap-1 rounded-full border px-2 text-xs transition ${
                    mia ? 'border-primary bg-primary-soft text-text' : 'border-border bg-surface-2 text-muted hover:bg-surface-3'
                  }`}
                >
                  {g.emoji} <span>{g.quienes.length}</span>
                </button>
              );
            })}
          </div>
        )}
      </div>
      {!mio && acciones}
    </div>
  );
}
