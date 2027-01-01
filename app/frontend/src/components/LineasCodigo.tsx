import type { ReactNode } from 'react';

/** Cuadro con código línea por línea: el mismo para las diferencias y para ver un script. */
export function LineasCodigo({ etiqueta, alto, children }: { etiqueta: string; alto?: number; children: ReactNode }) {
  return (
    <div className={`overflow-auto ${alto ? '' : 'max-h-96'}`} style={alto ? { maxHeight: alto } : undefined} tabIndex={0} aria-label={etiqueta}>
      <table className="w-full border-collapse whitespace-pre font-mono text-[11px] leading-5"><tbody>{children}</tbody></table>
    </div>
  );
}

export function NumeroDeLinea({ n }: { n: number | null }) {
  return <td className="select-none px-2 text-right text-faint">{n ?? ''}</td>;
}

/** El texto de la línea. Siempre como texto: nunca se interpreta como HTML. */
export function TextoDeLinea({ texto }: { texto: string }) {
  return <td className="w-full pr-3">{texto.replace(/\r?\n$/, '') || ' '}</td>;
}
