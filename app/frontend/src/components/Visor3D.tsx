import { useEffect, useRef, useState } from 'react';
import {
  AmbientLight, AnimationMixer, Box3, BufferAttribute, BufferGeometry, Color, DirectionalLight, DoubleSide, GridHelper, Group,
  HemisphereLight, Mesh, MeshBasicMaterial, MeshStandardMaterial, MOUSE, PerspectiveCamera, Points, PointsMaterial, Scene,
  SkeletonHelper, SkinnedMesh, Sphere, TOUCH, Vector3, WebGLRenderer, type AnimationAction, type Material, type Object3D,
} from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { cargarModelo, datosDe, mallasDe, materialesDe, soltar, type Datos } from '../lib/modelo3d';
import { extension, tiempo, type Fuente } from '../lib/recursos';
import { NoSePuedeVer } from './VistaRecurso';

const MUCHOS_POLIGONOS = 1_000_000;
const VELOCIDADES = [0.25, 0.5, 1, 2];
const numero = (n: number) => Math.round(n).toLocaleString('es-CO');
const medida = (n: number) => n.toLocaleString('es-CO', { maximumFractionDigits: n < 0.1 ? 3 : 2 });

interface Info extends Datos {
  medidas: [number, number, number];
  animaciones: { nombre: string; dura: number }[];
  faltan: string[];
}

interface Opciones { textura: boolean; malla: boolean; huesos: boolean }

const tono = (variable: string) => new Color(`rgb(${getComputedStyle(document.documentElement).getPropertyValue(variable).trim().split(/\s+/).join(',')})`);

/** La escena, fuera de React: dibuja solo cuando algo cambia o hay una animación andando. */
class Escena {
  private renderer: WebGLRenderer;
  private scene = new Scene();
  private camara = new PerspectiveCamera(40, 1, 0.01, 1000);
  private controles: OrbitControls;
  private esfera = new Sphere(new Vector3(), 1);
  private raiz: Object3D | null = null;
  private piso: GridHelper | null = null;
  private alambres: Mesh[] = [];
  private originales = new Map<Mesh, Material | Material[]>();
  private liso = new MeshStandardMaterial({ color: 0xb9bcc4, roughness: 0.85, side: DoubleSide });
  private linea = new MeshBasicMaterial({ wireframe: true, transparent: true, opacity: 0.55, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -1 });
  private esqueleto = new Group();
  private lineas: SkeletonHelper | null = null;
  private puntos: Points | null = null;
  private mezclador: AnimationMixer | null = null;
  private accion: AnimationAction | null = null;
  private pedido = 0;
  private antes = 0;
  private tamano: ResizeObserver;
  velocidad = 1;
  andando = false;
  alAvanzar: (t: number) => void = () => undefined;

  constructor(private lienzo: HTMLCanvasElement) {
    this.renderer = new WebGLRenderer({ canvas: lienzo, antialias: true, alpha: true });
    this.renderer.setPixelRatio(Math.min(2, window.devicePixelRatio));
    this.scene.add(new HemisphereLight(0xffffff, 0x9a9aa5, 1.6), new AmbientLight(0xffffff, 0.5));
    // La luz va con la cámara: se ve igual desde cualquier lado.
    const luz = new DirectionalLight(0xffffff, 1.9);
    luz.position.set(1, 1.5, 1);
    this.camara.add(luz);
    this.scene.add(this.camara, this.esqueleto);
    this.controles = new OrbitControls(this.camara, lienzo);
    this.controles.mouseButtons = { LEFT: MOUSE.ROTATE, MIDDLE: MOUSE.PAN, RIGHT: MOUSE.PAN };
    this.controles.touches = { ONE: TOUCH.ROTATE, TWO: TOUCH.DOLLY_PAN };
    this.controles.zoomToCursor = true;
    this.controles.addEventListener('change', this.pintar);
    this.tamano = new ResizeObserver(() => {
      const { clientWidth: w, clientHeight: h } = lienzo;
      if (!w || !h) return;
      this.renderer.setSize(w, h, false);
      this.camara.aspect = w / h;
      this.camara.updateProjectionMatrix();
      this.pintar();
    });
    this.tamano.observe(lienzo);
  }

  poner(raiz: Object3D, escala: number): [number, number, number] {
    this.raiz = raiz;
    this.scene.add(raiz);
    raiz.updateMatrixWorld(true);
    for (const m of mallasDe(raiz)) {
      this.originales.set(m, m.material);
      // Su caja no sigue a los huesos: sin esto desaparece al animarse.
      if (m instanceof SkinnedMesh) m.frustumCulled = false;
    }
    const caja = new Box3().setFromObject(raiz, true);
    raiz.traverse((o) => {
      if (!(o as { isBone?: boolean }).isBone) return;
      if (!this.lineas) {
        this.lineas = new SkeletonHelper(raiz);
        this.puntos = new Points(new BufferGeometry(), new PointsMaterial({ size: 6, sizeAttenuation: false, depthTest: false, transparent: true }));
        this.puntos.frustumCulled = false;
        this.puntos.renderOrder = 2;
        this.lineas.renderOrder = 1;
        this.esqueleto.add(this.lineas, this.puntos);
      }
      if (!this.originales.size) caja.expandByPoint(o.getWorldPosition(new Vector3()));
    });
    if (this.lineas && this.puntos) {
      this.puntos.geometry.setAttribute('position', new BufferAttribute(new Float32Array(this.lineas.bones.length * 3), 3));
    }
    caja.getBoundingSphere(this.esfera);
    const r = this.esfera.radius > 0 ? this.esfera.radius : 1;
    this.esfera.radius = r;
    this.camara.near = r / 200;
    this.camara.far = r * 60;
    this.controles.minDistance = r / 40;
    this.controles.maxDistance = r * 20;
    // Cuadros de un tamaño redondo (1, 2 o 5 por potencia de diez) según el modelo.
    const paso = r / 3;
    const potencia = 10 ** Math.floor(Math.log10(paso));
    const cuadro = [1, 2, 5, 10].map((n) => n * potencia).find((n) => n >= paso)!;
    this.piso = new GridHelper(cuadro * 20, 20);
    this.piso.position.set(this.esfera.center.x, caja.min.y, this.esfera.center.z);
    this.scene.add(this.piso);
    this.colores();
    this.encuadrar();
    const t = caja.getSize(new Vector3()).multiplyScalar(escala);
    return [t.x, t.y, t.z];
  }

  /** Toma los colores del tema actual. */
  colores() {
    if (this.piso) {
      const c = this.piso.geometry.getAttribute('color');
      const [fino, eje] = [tono('--c-border'), tono('--c-border-strong')];
      const medio = c.count / 2 - 2;
      for (let i = 0; i < c.count; i++) {
        const k = i >= medio && i < medio + 4 ? eje : fino;
        c.setXYZ(i, k.r, k.g, k.b);
      }
      c.needsUpdate = true;
    }
    this.linea.color = tono('--c-text');
    this.lineas?.setColors(new Color(0xf59e0b), new Color(0xf59e0b));
    (this.puntos?.material as PointsMaterial | undefined)?.color.set(0xef4444);
    this.pintar();
  }

  encuadrar() {
    const { center, radius } = this.esfera;
    const mitad = (this.camara.fov * Math.PI) / 360;
    const distancia = radius / Math.sin(Math.min(mitad, Math.atan(Math.tan(mitad) * this.camara.aspect)));
    this.camara.position.copy(center).add(new Vector3(0.55, 0.35, 1).normalize().multiplyScalar(distancia * 1.05));
    this.controles.target.copy(center);
    this.camara.updateProjectionMatrix();
    this.controles.update();
    this.pintar();
  }

  acercar(factor: number) {
    const d = this.camara.position.clone().sub(this.controles.target);
    const largo = Math.min(this.controles.maxDistance, Math.max(this.controles.minDistance, d.length() / factor));
    this.camara.position.copy(this.controles.target).add(d.setLength(largo));
    this.controles.update();
    this.pintar();
  }

  mostrar({ textura, malla, huesos }: Opciones) {
    for (const [m, original] of this.originales) {
      m.material = textura ? original : Array.isArray(original) ? original.map(() => this.liso) : this.liso;
    }
    if (malla && !this.alambres.length) {
      this.alambres = [...this.originales.keys()].map((m) => {
        // Comparte la geometría y el esqueleto: se mueve con el modelo sin gastar más memoria.
        const copia = m instanceof SkinnedMesh ? new SkinnedMesh(m.geometry, this.linea) : new Mesh(m.geometry, this.linea);
        if (m instanceof SkinnedMesh) (copia as SkinnedMesh).bind(m.skeleton, m.bindMatrix);
        copia.morphTargetInfluences = m.morphTargetInfluences;
        copia.morphTargetDictionary = m.morphTargetDictionary;
        copia.frustumCulled = m.frustumCulled;
        m.add(copia);
        return copia;
      });
    }
    this.alambres.forEach((a) => { a.visible = malla; });
    this.esqueleto.visible = huesos;
    this.pintar();
  }

  /** Deja lista una animación, detenida al comienzo. */
  elegir(clip: Object3D['animations'][number] | undefined) {
    this.mezclador?.stopAllAction();
    this.accion = null;
    if (!clip || !this.raiz) return this.pintar();
    this.mezclador ??= new AnimationMixer(this.raiz);
    this.accion = this.mezclador.clipAction(clip);
    this.accion.play();
    this.buscar(0);
  }

  buscar(t: number) {
    if (!this.accion) return;
    this.accion.time = t;
    this.mezclador!.update(0);
    this.pintar();
  }

  andar(si: boolean) {
    this.andando = si;
    this.antes = performance.now();
    this.pintar();
  }

  private pintar = () => {
    if (!this.pedido) this.pedido = requestAnimationFrame(this.cuadro);
  };

  private cuadro = (ahora: number) => {
    this.pedido = 0;
    if (this.andando && this.accion) {
      // Tras una pausa de la ventana no salta: sigue desde donde iba.
      this.mezclador!.update(Math.min(0.1, Math.max(0, ahora - this.antes) / 1000) * this.velocidad);
      this.antes = ahora;
      this.alAvanzar(this.accion.time);
    }
    if (this.esqueleto.visible && this.lineas && this.puntos) {
      this.raiz!.updateMatrixWorld(true);
      const p = this.puntos.geometry.attributes.position as BufferAttribute;
      const v = new Vector3();
      this.lineas.bones.forEach((b, i) => p.setXYZ(i, ...v.setFromMatrixPosition(b.matrixWorld).toArray()));
      p.needsUpdate = true;
    }
    this.renderer.render(this.scene, this.camara);
    if (this.andando) this.pintar();
  };

  cerrar() {
    cancelAnimationFrame(this.pedido);
    this.pedido = -1;
    this.andando = false;
    this.tamano.disconnect();
    this.controles.dispose();
    this.mezclador?.stopAllAction();
    if (this.raiz) this.mezclador?.uncacheRoot(this.raiz);
    soltar(this.scene, [this.liso, this.linea, ...[...this.originales].flatMap(([m, o]) => { m.material = o; return materialesDe(m); })]);
    this.renderer.dispose();
    this.renderer.forceContextLoss();
  }
}

function Boton({ activo, onClick, children, disabled, title }: { activo?: boolean; onClick: () => void; children: string; disabled?: boolean; title?: string }) {
  return (
    <button type="button" aria-pressed={activo} disabled={disabled} title={title} onClick={onClick}
      className={`btn-sm ${activo ? 'btn-outline border-primary bg-primary-soft text-text' : 'btn-outline'}`}>{children}</button>
  );
}

/** Visor de modelos, solo para mirar. Clic o un dedo gira, clic derecho o dos dedos mueve, la rueda acerca. */
export default function Visor3D({ fuente, junto, altura }: { fuente: Fuente; junto: Fuente[]; altura: number }) {
  const lienzo = useRef<HTMLCanvasElement>(null);
  const escena = useRef<Escena | null>(null);
  const clips = useRef<Object3D['animations']>([]);
  const [info, setInfo] = useState<Info | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ver, setVer] = useState<Opciones>({ textura: true, malla: false, huesos: false });
  const [clip, setClip] = useState(0);
  const [anda, setAnda] = useState(false);
  const [t, setT] = useState(0);
  const [velocidad, setVelocidad] = useState(1);
  // Al asignar o quitar una textura se vuelve a leer el modelo con ella.
  const clave = junto.map((j) => j.ruta).join('|');

  useEffect(() => {
    let vivo = true;
    let e: Escena | null = null;
    setInfo(null); setError(null); setAnda(false); setT(0); setClip(0);
    void (async () => {
      let modelo;
      try {
        modelo = await cargarModelo(fuente, junto);
      } catch {
        if (vivo) {
          setError(extension(fuente.nombre) === 'gltf'
            ? 'No se pudo leer este modelo. Si es un .gltf con archivos .bin aparte, expórtalo como .glb, que lleva todo junto.'
            : 'No se pudo leer este modelo: puede estar dañado o ser de una versión muy vieja. Se puede guardar igual.');
        }
        return;
      }
      const datos = datosDe(modelo.raiz);
      if (!vivo) return soltar(modelo.raiz);
      if (!datos.poligonos && !datos.huesos) { soltar(modelo.raiz); return setError('Este archivo no trae ningún modelo que mostrar.'); }
      try {
        e = new Escena(lienzo.current!);
      } catch {
        soltar(modelo.raiz);
        return setError('Este equipo no pudo abrir la vista 3D. El modelo se puede guardar igual.');
      }
      escena.current = e;
      clips.current = modelo.animaciones;
      e.alAvanzar = setT;
      const medidas = e.poner(modelo.raiz, modelo.escala);
      // Una animación sola (sin malla) se ve por sus huesos.
      const inicial = { textura: true, malla: false, huesos: !datos.poligonos };
      setVer(inicial);
      e.mostrar(inicial);
      e.elegir(modelo.animaciones[0]);
      setInfo({ ...datos, medidas, faltan: modelo.faltan, animaciones: modelo.animaciones.map((a, i) => ({ nombre: a.name.split('|').pop() || `Animación ${i + 1}`, dura: a.duration })) });
    })();
    return () => {
      vivo = false;
      escena.current = null;
      e?.cerrar();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fuente.ruta, fuente.delEquipo, fuente.version, clave]);

  useEffect(() => {
    const o = new MutationObserver(() => escena.current?.colores());
    o.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'data-theme', 'data-tema', 'style'] });
    return () => o.disconnect();
  }, []);

  const cambiar = (parte: Partial<Opciones>) => {
    const nuevo = { ...ver, ...parte };
    setVer(nuevo);
    escena.current?.mostrar(nuevo);
  };
  const andar = (si: boolean) => { setAnda(si); escena.current?.andar(si); };
  const actual = info?.animaciones[clip];

  if (error) return <NoSePuedeVer texto={error} />;
  return (
    <div>
      <div className="relative bg-surface-2" style={{ height: altura }}>
        {/* `key`: un lienzo cerrado no se puede volver a usar. */}
        <canvas key={`${fuente.ruta}|${fuente.version}|${clave}`} ref={lienzo} className="block h-full w-full touch-none" aria-label={`Modelo ${fuente.nombre}`}
          onContextMenu={(ev) => ev.preventDefault()} />
        {!info && <p role="status" className="absolute inset-0 grid place-items-center text-xs text-muted">Abriendo modelo…</p>}
        {info && (
          <div className="absolute bottom-3 left-3 flex flex-col gap-1.5">
            {([['+', 'Acercar', () => escena.current?.acercar(1.3)], ['−', 'Alejar', () => escena.current?.acercar(1 / 1.3)]] as const).map(([signo, nombre, hacer]) => (
              <button key={nombre} type="button" title={nombre} aria-label={nombre} onClick={hacer}
                className="grid h-8 w-8 place-items-center rounded-lg border border-border bg-surface text-base leading-none text-muted hover:border-border-strong hover:text-text">{signo}</button>
            ))}
          </div>
        )}
      </div>
      {info && (
        <div className="space-y-2 border-t border-border p-2 text-xs text-muted">
          <div className="flex flex-wrap items-center gap-1.5">
            <Boton activo={ver.textura} disabled={!info.poligonos} onClick={() => cambiar({ textura: !ver.textura })}>Textura</Boton>
            <Boton activo={ver.malla} disabled={!info.poligonos} onClick={() => cambiar({ malla: !ver.malla })}>Malla</Boton>
            <Boton activo={ver.huesos} disabled={!info.huesos} title={info.huesos ? undefined : 'Este modelo no trae huesos'} onClick={() => cambiar({ huesos: !ver.huesos })}>Huesos</Boton>
            <span className="flex-1" />
            <Boton onClick={() => escena.current?.encuadrar()}>Centrar</Boton>
          </div>
          {actual ? (
            <div className="flex flex-wrap items-center gap-2">
              <button type="button" className="btn-primary h-8 w-8 shrink-0 rounded-full p-0" onClick={() => andar(!anda)} aria-label={anda ? 'Pausar' : 'Reproducir'} title={anda ? 'Pausar' : 'Reproducir'}>
                <svg viewBox="0 0 24 24" className="h-4 w-4" fill="currentColor" aria-hidden="true"><path d={anda ? 'M6 5h4v14H6zM14 5h4v14h-4z' : 'M8 5v14l11-7z'} /></svg>
              </button>
              <span className="shrink-0 tabular-nums">{tiempo(t, true)} / {tiempo(actual.dura, true)}</span>
              <input type="range" className="deslizador min-w-24 flex-1" aria-label="Tiempo" min={0} max={actual.dura} step="any" value={Math.min(t, actual.dura)}
                onChange={(ev) => { const s = Number(ev.target.value); setT(s); escena.current?.buscar(s); }} />
              <select className="input w-auto py-1 text-xs" aria-label="Velocidad" value={velocidad}
                onChange={(ev) => { const v = Number(ev.target.value); setVelocidad(v); if (escena.current) escena.current.velocidad = v; }}>
                {VELOCIDADES.map((v) => <option key={v} value={v}>{v.toLocaleString('es-CO')}×</option>)}
              </select>
              {info.animaciones.length > 1 ? (
                <select className="input w-full py-1 text-xs" aria-label="Animación" value={clip}
                  onChange={(ev) => { const i = Number(ev.target.value); setClip(i); setT(0); escena.current?.elegir(clips.current[i]); }}>
                  {info.animaciones.map((a, i) => <option key={i} value={i}>{a.nombre} ({tiempo(a.dura, true)})</option>)}
                </select>
              ) : <span className="w-full truncate text-[11px] text-faint">Animación: {actual.nombre}</span>}
            </div>
          ) : <p className="text-[11px] text-faint">Este modelo no trae animaciones.</p>}
          <p className="text-[11px] tabular-nums text-faint">
            {numero(info.poligonos)} polígonos (triángulos) · {numero(info.vertices)} vértices · {numero(info.huesos)} huesos · {numero(info.materiales)} {info.materiales === 1 ? 'material' : 'materiales'} · <span className="whitespace-nowrap">{info.medidas.map(medida).join(' × ')} m</span>
          </p>
          {info.poligonos > MUCHOS_POLIGONOS && <p className="text-[11px] text-amber-300">Es un modelo muy pesado: puede ir lento aquí y en el juego.</p>}
          {info.faltan.length > 0 && (
            <p className="break-words text-[11px] text-amber-300">
              No se encontró {info.faltan.slice(0, 6).join(', ')}{info.faltan.length > 6 ? ` y ${info.faltan.length - 6} más` : ''}: esa parte se ve gris. Asígnala junto con el modelo.
            </p>
          )}
        </div>
      )}
    </div>
  );
}
