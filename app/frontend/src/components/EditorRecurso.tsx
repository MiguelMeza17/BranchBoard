import { useEffect, useState } from 'react';
import { api, mensajeDeError } from '../lib/api';
import { extension, fuenteDeBorrador, tiempo, type Borrador, type Onda, type Recorte } from '../lib/recursos';
import { usePasos } from '../lib/usePasos';
import { OndaAudio } from './OndaAudio';
import { Reproductor } from './Reproductor';
import { NoSePuedeVer, useUrl, VistaRecurso } from './VistaRecurso';
import { VisorCodigo } from './VisorCodigo';
import { VisorImagen } from './VisorImagen';

/** El archivo elegido, antes de guardarlo: se ve, y se recorta (imagen, audio) o se edita (script). El original no cambia. */
export function EditorRecurso({ borrador, junto, altura, onRecorte, onTexto }: {
  borrador: Borrador;
  junto: Borrador[];
  altura: number;
  onRecorte: (r: Recorte | null) => void;
  onTexto: (t: string | null) => void;
}) {
  const { archivo: a, recorte } = borrador;
  const fuente = fuenteDeBorrador(borrador);
  const { url, error, falla } = useUrl(fuente);
  const pasos = usePasos(recorte, onRecorte, a.origen);
  const [onda, setOnda] = useState<Onda | null>(null);
  const [errorOnda, setErrorOnda] = useState<string | null>(null);
  const conOnda = a.clase === 'audio' && !a.sin_recorte;
  useEffect(() => {
    if (!conOnda) return;
    let vivo = true;
    setOnda(null); setErrorOnda(null);
    api.ondaAudio(a.origen).then((o) => vivo && setOnda(o)).catch((e) => vivo && setErrorOnda(mensajeDeError(e)));
    return () => { vivo = false; };
  }, [conOnda, a.origen]);

  const recortable = (a.clase === 'imagen' || a.clase === 'audio') && !a.sin_recorte && !error && !errorOnda;
  if (a.clase === 'script') return <VisorCodigo fuente={fuente} altura={altura} edicion={{ texto: borrador.texto, onTexto }} />;
  if (a.clase !== 'imagen' && a.clase !== 'audio') return <VistaRecurso fuente={fuente} junto={junto.map(fuenteDeBorrador)} altura={altura} />;

  const empezar = () => {
    pasos.antes();
    const [w, h] = [a.ancho!, a.alto!];
    const [x, y] = [Math.round(w * 0.1), Math.round(h * 0.1)];
    onRecorte({ tipo: 'imagen', x, y, ancho: Math.max(1, w - 2 * x), alto: Math.max(1, h - 2 * y) });
  };
  const marco = recorte?.tipo === 'imagen' ? recorte : null;
  const tramo = recorte?.tipo === 'audio' ? recorte : null;
  return (
    <div>
      {error ? <NoSePuedeVer texto={error} /> : a.clase === 'imagen' ? (
        url ? (
          <VisorImagen src={url} ancho={a.ancho} alto={a.alto} altura={altura} recorte={marco} onRecorte={onRecorte} pasos={pasos} onError={falla} />
        ) : <p role="status" className="p-4 text-xs text-muted">Cargando imagen…</p>
      ) : (
        <Reproductor fuente={fuente} src={url} altura={altura} tramo={tramo}
          barra={onda ? (t, buscar) => (
            <OndaAudio onda={onda} tramo={tramo} t={t} onBuscar={buscar} antes={pasos.antes} onTramo={(r) => onRecorte({ tipo: 'audio', ...r })} />
          ) : undefined} />
      )}
      <div className="flex flex-wrap items-center gap-2 border-t border-border p-2 text-xs text-muted">
        {recortable && a.clase === 'imagen' && !marco && <button type="button" className="btn-outline btn-sm" disabled={!url} onClick={empezar}>Recortar</button>}
        {recortable && pasos.hay && <button type="button" className="btn-outline btn-sm" onClick={pasos.deshacer}>Deshacer</button>}
        {recorte && <button type="button" className="btn-ghost btn-sm" onClick={() => { pasos.antes(); onRecorte(null); }}>Quitar recorte</button>}
        <span className="min-w-0 flex-1">
          {a.sin_recorte ?? (errorOnda ? 'Este audio no se puede recortar aquí: se guarda entero.'
            : marco ? `Se guardará de ${marco.ancho} × ${marco.alto} px (original: ${a.ancho} × ${a.alto}).`
            : tramo ? `Se guardará de ${tiempo(tramo.desde, true)} a ${tiempo(tramo.hasta, true)}${extension(a.nombre) === 'wav' ? '.' : `, en .wav: BranchBoard no vuelve a comprimir en .${extension(a.nombre)}.`}`
            : a.clase === 'imagen' ? `${a.ancho} × ${a.alto} px` : conOnda && !onda ? 'Leyendo el sonido…' : 'Arrastra las puntas para recortar.')}
        </span>
      </div>
    </div>
  );
}
