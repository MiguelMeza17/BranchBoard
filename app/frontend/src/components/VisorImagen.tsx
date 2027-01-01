import { useEffect, useMemo, useRef, useState } from 'react';
import ReactFlow, { applyNodeChanges, NodeResizer, useStore as useFlow, type Node, type NodeChange, type NodeProps, type ReactFlowInstance } from 'reactflow';
import 'reactflow/dist/style.css';
import { BotonesZoom, usePellizco } from '../lib/zoom';
import type { Recorte } from '../lib/recursos';
import type { Pasos } from '../lib/usePasos';

// Se acerca, se aleja y se mueve igual que Branches porque es lo mismo: React Flow con la imagen como nodo.
const ZOOM = { min: 0.1, max: 40 };
const LADO = 600; // lado mayor de la imagen dentro del lienzo, sin importar sus píxeles

export type RecorteImagen = Extract<Recorte, { tipo: 'imagen' }>;

function NodoImagen({ data }: NodeProps<{ src: string }>) {
  return <img src={data.src} alt="" draggable={false} className="cuadricula block h-full w-full" />;
}

function NodoRecorte({ data }: NodeProps<{ antes: () => void; minimo: number }>) {
  // Las esquinas miden siempre lo mismo en pantalla, por más que se acerque la imagen.
  const zoom = useFlow((s) => s.transform[2]);
  const lado = 12 / zoom;
  return (
    <>
      <NodeResizer
        minWidth={data.minimo}
        minHeight={data.minimo}
        onResizeStart={data.antes}
        handleStyle={{ width: lado, height: lado, borderRadius: lado / 4, borderWidth: 1 / zoom, background: 'rgb(var(--c-primary))' }}
        lineStyle={{ borderWidth: 2 / zoom, borderColor: 'rgb(var(--c-primary))' }}
      />
      <div className="h-full w-full cursor-move" style={{ boxShadow: '0 0 0 99999px rgb(0 0 0 / 0.55)' }} />
    </>
  );
}
const TIPOS = { imagen: NodoImagen, recorte: NodoRecorte };

interface Props {
  src: string;
  /** Píxeles de verdad; si no se saben, los de la imagen que llega. */
  ancho?: number | null;
  alto?: number | null;
  altura: number;
  recorte?: RecorteImagen | null;
  onRecorte?: (r: RecorteImagen) => void;
  pasos?: Pasos;
  onError: () => void;
}

export function VisorImagen({ src, ancho, alto, altura, recorte, onRecorte, pasos, onError }: Props) {
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  useEffect(() => {
    let vivo = true;
    setNatural(null);
    const img = new Image();
    img.onload = () => vivo && setNatural({ w: img.naturalWidth || 300, h: img.naturalHeight || 300 });
    img.onerror = () => vivo && onError();
    img.src = src;
    return () => { vivo = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [src]);
  if (!natural) return <p role="status" className="p-4 text-xs text-muted">Cargando imagen…</p>;
  const w = ancho ?? natural.w;
  const h = alto ?? natural.h;
  return <Lienzo key={src} {...{ src, w, h, altura, recorte, onRecorte, pasos }} />;
}

function Lienzo({ src, w, h, altura, recorte, onRecorte, pasos }: Omit<Props, 'ancho' | 'alto' | 'onError'> & { w: number; h: number }) {
  const escala = Math.max(w, h) / LADO; // píxeles por unidad del lienzo
  const [W, H] = [w / escala, h / escala];
  const panel = useRef<HTMLDivElement>(null);
  const [rf, setRf] = useState<ReactFlowInstance | null>(null);
  usePellizco(panel, rf, ZOOM);
  const antes = useRef(pasos?.antes);
  antes.current = pasos?.antes;

  const imagen = useMemo<Node>(
    () => ({ id: 'imagen', type: 'imagen', position: { x: 0, y: 0 }, data: { src }, draggable: false, selectable: false, style: { width: W, height: H } }),
    [src, W, H],
  );
  const [nodos, setNodos] = useState<Node[]>([imagen]);
  const aPixeles = (n: Node): RecorteImagen => {
    const [an, al] = [Number(n.style!.width), Number(n.style!.height)];
    const x = Math.min(w - 1, Math.max(0, Math.round(n.position.x * escala)));
    const y = Math.min(h - 1, Math.max(0, Math.round(n.position.y * escala)));
    return { tipo: 'imagen', x, y, ancho: Math.min(w - x, Math.max(1, Math.round(an * escala))), alto: Math.min(h - y, Math.max(1, Math.round(al * escala))) };
  };
  const igual = (a: RecorteImagen, b: RecorteImagen) => a.x === b.x && a.y === b.y && a.ancho === b.ancho && a.alto === b.alto;

  // Lo que llega de afuera (empezar a recortar, deshacer, quitar) se pasa al marco.
  useEffect(() => {
    setNodos((ns) => {
      const base = ns.find((n) => n.id === 'imagen') ?? imagen;
      if (!recorte) return [base];
      const marco = ns.find((n) => n.id === 'recorte');
      if (marco && igual(aPixeles(marco), recorte)) return ns;
      const [an, al] = [recorte.ancho / escala, recorte.alto / escala];
      return [base, {
        ...marco, id: 'recorte', type: 'recorte', position: { x: recorte.x / escala, y: recorte.y / escala },
        data: { antes: () => antes.current?.(), minimo: Math.max(2, 1 / escala) }, zIndex: 10, selected: true, style: { width: an, height: al }, width: an, height: al,
      }];
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recorte, imagen]);

  const alCambiar = (cambios: NodeChange[]) => {
    const suyos = cambios.filter((c) => 'id' in c && c.id === 'recorte' && ((c.type === 'position' && c.position) || (c.type === 'dimensions' && c.updateStyle)));
    const estira = suyos.some((c) => c.type === 'dimensions');
    const siguientes = applyNodeChanges(cambios.filter((c) => c.type !== 'remove' && c.type !== 'select'), nodos).map((n) => {
      if (n.id !== 'recorte' || !suyos.length) return n;
      // El marco no sale de la imagen: al estirar se frena ese borde; al mover, se frena entero.
      let { x, y } = n.position;
      let [an, al] = [Number(n.style!.width), Number(n.style!.height)];
      if (estira) {
        const [fx, fy] = [Math.min(W, x + an), Math.min(H, y + al)];
        x = Math.max(0, x); y = Math.max(0, y);
        an = fx - x; al = fy - y;
      } else {
        x = Math.min(W - an, Math.max(0, x)); y = Math.min(H - al, Math.max(0, y));
      }
      return { ...n, position: { x, y }, width: an, height: al, style: { ...n.style, width: an, height: al } };
    });
    setNodos(siguientes);
    const marco = siguientes.find((n) => n.id === 'recorte');
    if (suyos.length && marco) onRecorte?.(aPixeles(marco));
  };

  return (
    <div ref={panel} className="visor-imagen w-full bg-surface-2" style={{ height: altura }}>
      <ReactFlow
        nodes={nodos}
        edges={[]}
        nodeTypes={TIPOS}
        onInit={setRf}
        onNodesChange={alCambiar}
        onNodeDragStart={(_, n) => n.id === 'recorte' && antes.current?.()}
        fitView
        fitViewOptions={{ padding: 0.06 }}
        minZoom={ZOOM.min}
        maxZoom={ZOOM.max}
        proOptions={{ hideAttribution: true }}
        nodesConnectable={false}
        deleteKeyCode={null}
        panOnDrag
        panOnScroll
        zoomOnPinch
      >
        <BotonesZoom rf={rf} {...ZOOM} />
      </ReactFlow>
    </div>
  );
}
