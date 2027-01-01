import { useEffect, useRef, useState } from 'react';
import { api, mensajeDeError } from '../lib/api';
import { seComentaConBarras } from '../lib/edicionCodigo';
import { avisoDeClase, extension, type Fuente, type TextoScript } from '../lib/recursos';
import { comentar, EditorCodigo } from './EditorCodigo';
import { Icono } from './Icono';
import { LineasCodigo, NumeroDeLinea, TextoDeLinea } from './LineasCodigo';

/** Un script. Con `edicion` (antes de guardarlo) también se puede cambiar: `texto` es `null` si está igual. */
export function VisorCodigo({ fuente, altura, edicion }: {
  fuente: Fuente;
  altura: number;
  edicion?: { texto: string | null; onTexto: (t: string | null) => void };
}) {
  const [datos, setDatos] = useState<TextoScript | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editando, setEditando] = useState(false);
  const [clases, setClases] = useState<string[]>([]);
  const caja = useRef<HTMLTextAreaElement>(null);
  const boton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let vivo = true;
    setDatos(null); setError(null);
    api.leerScript(fuente.ruta, fuente.delEquipo).then((d) => {
      // El cuadro de texto solo usa `\n`; al guardar vuelven los saltos del archivo.
      if (vivo) setDatos({ ...d, texto: d.texto.replace(/\r\n?/g, '\n') });
    }).catch((e) => vivo && setError(mensajeDeError(e)));
    return () => { vivo = false; };
  }, [fuente.ruta, fuente.delEquipo, fuente.version]);

  const editado = edicion?.texto ?? null;
  useEffect(() => {
    if (!datos) return;
    if (editado === null || extension(fuente.nombre) !== 'cs') { setClases(datos.clases); return; }
    let vivo = true;
    const espera = setTimeout(() => void api.clasesDeScript(editado).then((c) => vivo && setClases(c)).catch(() => undefined), 250);
    return () => { vivo = false; clearTimeout(espera); };
  }, [datos, editado, fuente.nombre]);

  if (error) return <p role="alert" className="p-3 text-xs text-red-300">{error}</p>;
  if (!datos) return <p role="status" className="p-3 text-xs text-muted">Cargando archivo…</p>;
  const texto = editado ?? datos.texto;
  const avisos = [datos.aviso, avisoDeClase(fuente.nombre, clases)].filter(Boolean);
  const etiqueta = `Código de ${fuente.nombre}`;
  const conBarras = seComentaConBarras(fuente.nombre);
  return (
    <div className="min-w-0 bg-surface">
      {avisos.map((a) => (
        <p key={a} className="flex items-start gap-2 border-b border-border p-2 text-xs text-amber-300">
          <Icono nombre="alerta" className="mt-0.5 h-3.5 w-3.5 shrink-0" sinColor />{a}
        </p>
      ))}
      {edicion && editando ? (
        <EditorCodigo caja={caja} etiqueta={etiqueta} texto={texto} altura={altura} conBarras={conBarras}
          onTexto={(t) => edicion.onTexto(t === datos.texto ? null : t)} onSalir={() => boton.current?.focus()} />
      ) : texto.trim() ? (
        <LineasCodigo etiqueta={etiqueta} alto={altura}>
          {texto.replace(/\n$/, '').split('\n').map((l, i) => (
            <tr key={i} className="text-text"><NumeroDeLinea n={i + 1} /><TextoDeLinea texto={l} /></tr>
          ))}
        </LineasCodigo>
      ) : <p className="p-4 text-xs text-muted">El archivo está vacío.</p>}
      {edicion && datos.editable && (
        <div className="flex flex-wrap items-center gap-2 border-t border-border p-2 text-xs text-muted">
          <button ref={boton} type="button" className="btn-outline btn-sm" onClick={() => setEditando(!editando)}>{editando ? 'Listo' : 'Editar'}</button>
          {editando && conBarras && (
            // Sin quitarle el cursor al código: se comenta lo que está seleccionado.
            <button type="button" className="btn-outline btn-sm" title="Pone o quita // en las líneas seleccionadas (Ctrl + /)"
              onMouseDown={(e) => e.preventDefault()} onClick={() => caja.current && comentar(caja.current)}>Comentar</button>
          )}
          {editado !== null && !editando && <button type="button" className="btn-ghost btn-sm" onClick={() => edicion.onTexto(null)}>Quitar cambios</button>}
          <span className="min-w-0 flex-1 basis-40">
            {editado !== null ? 'Se guardará con tus cambios. El archivo original no cambia.'
              : editando ? `Ctrl + Z deshace${conBarras ? ' y Ctrl + / comenta' : ''}.` : ''}
          </span>
        </div>
      )}
    </div>
  );
}
