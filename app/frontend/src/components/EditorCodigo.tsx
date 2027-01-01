import { useEffect, useRef, type KeyboardEvent, type RefObject } from 'react';
import { alternarComentario, nuevaLinea, quitarSangria, sangrar, type Cambio } from '../lib/edicionCodigo';

const LINEA = 20;

/** Cambia el texto como si se escribiera: así Ctrl+Z y Ctrl+Y también sirven para esto. */
function aplicar(t: HTMLTextAreaElement, c: Cambio | null) {
  if (!c) return;
  t.focus();
  t.setSelectionRange(c.desde, c.hasta);
  // `execCommand` está en desuso, pero es lo único que entra en el historial del cuadro de texto.
  document.execCommand(c.nuevo ? 'insertText' : 'delete', false, c.nuevo);
  t.setSelectionRange(...c.seleccion);
}

export const comentar = (t: HTMLTextAreaElement) => aplicar(t, alternarComentario(t.value, t.selectionStart, t.selectionEnd));

/** El código para escribir, con sus números de línea y el mismo aspecto del visor. */
export function EditorCodigo({ caja, etiqueta, texto, altura, conBarras, onTexto, onSalir }: {
  caja: RefObject<HTMLTextAreaElement>;
  etiqueta: string;
  texto: string;
  altura: number;
  conBarras: boolean;
  onTexto: (t: string) => void;
  onSalir: () => void;
}) {
  const numeros = useRef<HTMLPreElement>(null);
  const lineas = texto.split('\n').length;
  useEffect(() => {
    const t = caja.current!;
    t.focus({ preventScroll: true });
    t.setSelectionRange(0, 0);
    t.scrollTop = 0;
  }, [caja]);

  const tecla = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing) return;
    const t = e.currentTarget;
    const pos = [t.value, t.selectionStart, t.selectionEnd] as const;
    const ctrl = (e.ctrlKey || e.metaKey) && !e.altKey;
    if (e.key === 'Escape') {
      // Tab escribe: Escape es la salida con el teclado, y no cierra los detalles.
      e.stopPropagation();
      onSalir();
    } else if (e.key === 'Tab' && !ctrl) {
      e.preventDefault();
      aplicar(t, e.shiftKey ? quitarSangria(...pos) : sangrar(...pos));
    } else if (e.key === 'Enter' && !ctrl && !e.shiftKey) {
      e.preventDefault();
      aplicar(t, nuevaLinea(...pos));
      // Al escribir así, el cuadro no baja solo hasta el cursor.
      const y = t.value.slice(0, t.selectionStart).split('\n').length * LINEA;
      if (y > t.scrollTop + t.clientHeight) t.scrollTop = y - t.clientHeight;
      t.scrollLeft = 0;
    } else if (conBarras && ctrl && (e.key === '/' || e.code === 'NumpadDivide')) {
      // En un teclado en español `/` es Mayús + 7.
      e.preventDefault();
      comentar(t);
    }
  };

  return (
    <div className="flex overflow-hidden font-mono text-[11px] leading-5" style={{ height: Math.min(altura, Math.max(6, lineas + 1) * LINEA) }}>
      <div className="shrink-0 overflow-hidden" aria-hidden="true">
        <pre ref={numeros} className="select-none px-2 text-right font-mono text-faint">
          {Array.from({ length: lineas }, (_, i) => i + 1).join('\n')}
        </pre>
      </div>
      <textarea
        ref={caja}
        aria-label={etiqueta}
        defaultValue={texto}
        wrap="off"
        spellCheck={false}
        autoCapitalize="off"
        autoComplete="off"
        className="min-w-0 flex-1 resize-none overflow-auto whitespace-pre border-0 bg-transparent p-0 pr-3 text-text outline-none"
        onChange={(e) => onTexto(e.target.value)}
        onKeyDown={tecla}
        onScroll={(e) => { if (numeros.current) numeros.current.style.transform = `translateY(-${e.currentTarget.scrollTop}px)`; }}
      />
    </div>
  );
}
