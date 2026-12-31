import { useEffect, useState } from 'react';
import { useStore } from '../store/useStore';
import { api, mensajeDeError } from '../lib/api';
import { Avatar } from './primitives';
import type { Comentario, Tarea } from '../types';

// Comentarios de una tarea, del más nuevo al más antiguo. Los que deja una IA por MCP llevan su nombre
// junto al de la persona que la conectó.
export function ComentariosTarea({ tarea }: { tarea: Tarea }) {
  const usuarios = useStore((s) => s.usuarios);
  const yo = useStore((s) => s.currentUser().email);
  const showToast = useStore((s) => s.showToast);
  const versionDatos = useStore((s) => s.versionDatos);
  const [lista, setLista] = useState<Comentario[]>([]);
  const [texto, setTexto] = useState('');
  const [enviando, setEnviando] = useState(false);

  // Otra tarea: no se arrastra lo de la anterior.
  useEffect(() => {
    setLista([]);
    setTexto('');
  }, [tarea.id]);
  useEffect(() => {
    let vigente = true;
    void api
      .listarComentarios(tarea.id)
      .then((l) => vigente && setLista(l))
      .catch((e) => vigente && showToast(mensajeDeError(e), 'danger'));
    return () => {
      vigente = false;
    };
  }, [tarea.id, versionDatos, showToast]);

  const enviar = async () => {
    setEnviando(true);
    try {
      const nuevo = await api.comentarTarea(tarea.id, texto.trim(), yo);
      setLista((l) => [...l.filter((c) => c.id !== nuevo.id), nuevo]);
      setTexto('');
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setEnviando(false);
    }
  };

  const nombre = (email: string) => {
    const u = usuarios.find((x) => x.email === email);
    return u ? `${u.nombre} ${u.apellido}`.trim() : email;
  };

  return (
    <div className="rounded-xl border border-border bg-surface p-3">
      <dt className="mb-2 text-xs font-semibold text-muted">Comentarios ({lista.length})</dt>
      <div className="flex items-end gap-2">
        <textarea
          className="input min-h-[2.5rem] flex-1 resize-y text-[13px]"
          rows={1}
          maxLength={4000}
          placeholder="Escribe un comentario"
          aria-label="Comentario"
          value={texto}
          onChange={(e) => setTexto(e.target.value)}
        />
        <button className="btn-outline btn-sm" disabled={enviando || !texto.trim()} onClick={() => void enviar()}>
          Comentar
        </button>
      </div>
      {lista.length > 0 && (
        <ul className="mt-2 max-h-56 space-y-1 overflow-y-auto overflow-x-hidden">
          {[...lista].reverse().map((c) => (
            <li key={c.id} className="rounded-lg border border-border bg-surface-2 px-3 py-1.5">
              <div className="flex flex-wrap items-center gap-2 text-[11px] text-faint">
                <Avatar email={c.autor} size={18} />
                <span className="text-muted">{nombre(c.autor)}</span>
                {c.ia && <span className="chip border border-primary/40 bg-primary/15 text-primary">{c.ia}</span>}
                <span>{new Date(c.fecha).toLocaleString()}</span>
              </div>
              <p className="mt-1 whitespace-pre-wrap break-words text-[12px] text-text">{c.texto}</p>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
