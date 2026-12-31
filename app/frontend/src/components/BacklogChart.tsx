import { Line } from 'react-chartjs-2';
import type { Chart, ChartData, ChartOptions, ScriptableContext } from 'chart.js';
import { enLienzo } from '../lib/charts';
import { useTema } from '../lib/tema';
import { ESTADOS, type Sprint, type Tarea } from '../types';
import { estadoMeta } from '../lib/ui';
import { IconoEnLinea } from './Icono';
import { REJILLA, TINTA, TINTA_SUAVE, VERDE, fechaCorta, lineaHoy, lineaMeta, listarDias, sumarDias } from './BurndownChart';

// Avance de un backlog (sin fecha de fin): el ritmo se mide con las últimas 4 semanas, o con los días que
// lleve si empezó hace menos (mínimo una semana, para que un solo día no lo dispare). Mismas reglas en avance.rs.
const VENTANA_DIAS = 28;
const VENTANA_MINIMA = 7;
const MAX_PROYECCION_DIAS = 365;

const degradado = (rgb: string, alfa: number) => (ctx: ScriptableContext<'line'>) => {
  const { chart } = ctx;
  if (!chart.chartArea) return 'transparent';
  const g = chart.ctx.createLinearGradient(0, chart.chartArea.top, 0, chart.chartArea.bottom);
  g.addColorStop(0, `rgba(${rgb},${alfa})`);
  g.addColorStop(1, `rgba(${rgb},0)`);
  return g;
};

const tooltip = {
  backgroundColor: 'var(--t-flotante)',
  borderColor: 'rgb(var(--c-border))',
  borderWidth: 1,
  titleColor: 'rgb(var(--c-text))',
  bodyColor: TINTA,
  padding: 10,
  cornerRadius: 8,
  boxPadding: 4,
  usePointStyle: true,
};

// "7 de enero": con el mes completo no se confunde con una cantidad de días.
const fechaLarga = (iso: string) =>
  new Date(`${iso}T12:00:00`).toLocaleDateString('es', { day: 'numeric', month: 'long' });

// La fecha estimada, escrita donde la recta de proyección llega a 0.
const etiquetaFin = (texto: string | null) => ({
  id: 'etiquetaFin',
  afterDatasetsDraw(chart: Chart) {
    const punto = chart.getDatasetMeta(1)?.data?.[1];
    if (!texto || !punto) return;
    const { ctx } = chart;
    ctx.save();
    ctx.font = '600 12px Inter, sans-serif';
    const ancho = ctx.measureText(texto).width + 14;
    const x = punto.x + 8 - ancho;
    const y = punto.y + 12; // debajo: el 0 está arriba del todo
    // Con fondo: la recta pasa por detrás y no tapa la fecha.
    ctx.fillStyle = enLienzo('var(--t-flotante)');
    ctx.strokeStyle = 'rgba(34,197,94,0.5)';
    ctx.beginPath();
    ctx.roundRect(x, y, ancho, 22, 6);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = enLienzo('var(--t-verde-claro)');
    ctx.textBaseline = 'middle';
    ctx.fillText(texto, x + 7, y + 11.5);
    ctx.restore();
  },
});

function Dato({ titulo, valor, tono }: { titulo: string; valor: string; tono?: string }) {
  return (
    <div>
      <dt className="text-[11px] uppercase tracking-wide text-faint">{titulo}</dt>
      <dd className={`mt-0.5 text-sm font-semibold tabular-nums ${tono ?? 'text-text'}`}>{valor}</dd>
    </div>
  );
}

function Leyenda({ items }: { items: { nombre: string; estilo: React.CSSProperties }[] }) {
  return (
    <ul className="mt-3 flex flex-wrap items-center gap-5 text-xs text-muted">
      {items.map((l) => (
        <li key={l.nombre} className="flex items-center gap-2">
          <span className="inline-block w-5 rounded-full" style={l.estilo} />
          {l.nombre}
        </li>
      ))}
    </ul>
  );
}

/** Cómo están hoy las tareas: una barra repartida por estado y su cuenta. */
function PorEstado({ tareas }: { tareas: Tarea[] }) {
  const cuentas = ESTADOS.map((e) => ({ ...estadoMeta[e], n: tareas.filter((t) => t.estado === e).length })).filter((c) => c.n > 0);
  return (
    <div className="mb-6">
      <div className="flex h-2 gap-0.5 overflow-hidden rounded-full" aria-hidden="true">
        {cuentas.map((c) => (
          <span key={c.label} style={{ flexGrow: c.n, background: c.dot }} />
        ))}
      </div>
      <ul className="mt-2.5 flex flex-wrap gap-x-6 gap-y-1.5 text-xs text-muted">
        {cuentas.map((c) => (
          <li key={c.label} className="flex items-center gap-2">
            <span className="h-2 w-2 rounded-full" style={{ background: c.dot }} />
            {c.label}
            <span className="font-semibold tabular-nums text-text">{c.n}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Avance de un backlog, o de todo el proyecto (`general`). */
export function BacklogChart({ backlog, tareas, general }: { backlog: Sprint; tareas: Tarea[]; general?: boolean }) {
  // Vuelve a pintar el lienzo al cambiar de modo.
  useTema((s) => s.tema);
  const hoy = new Date().toISOString().slice(0, 10);
  const primera = tareas.reduce((min, t) => (t.fecha_creacion < min ? t.fecha_creacion : min), backlog.fecha_inicio);
  const diasTranscurridos = listarDias(primera, hoy < primera ? primera : hoy).length;
  // Terminado: la gráfica acaba el día en que se cerró la última tarea.
  const ultimoCierre = tareas.every((t) => t.fecha_completada)
    ? tareas.reduce((max, t) => (t.fecha_completada! > max ? t.fecha_completada! : max), primera)
    : hoy;
  const fin = ultimoCierre < hoy ? ultimoCierre : hoy;
  const dias = listarDias(primera, fin < primera ? primera : fin);
  const idxHoy = dias.length - 1;

  const totales = dias.map((d) => tareas.filter((t) => t.fecha_creacion <= d).length);
  const hechas = dias.map((d) => tareas.filter((t) => t.fecha_completada && t.fecha_completada <= d).length);
  const restantesSerie = dias.map((_, i) => totales[i] - hechas[i]);
  const total = tareas.length;
  const terminadas = hechas[idxHoy] ?? 0;
  const restantes = total - terminadas;

  // Ritmo: tareas terminadas y tareas nuevas en las últimas 4 semanas.
  const desde = sumarDias(hoy, -VENTANA_DIAS);
  const salen = tareas.filter((t) => t.fecha_completada && t.fecha_completada > desde).length;
  const entran = tareas.filter((t) => t.fecha_creacion > desde).length;
  const ventana = Math.min(VENTANA_DIAS, Math.max(VENTANA_MINIMA, diasTranscurridos));
  const porSemana = (n: number) => (n * 7) / ventana;
  // Proyección prudente: el más lento entre el ritmo reciente y el de todo el recorrido, para que unas
  // semanas muy buenas no prometan una fecha irreal. Sin cierres recientes, el de todo el recorrido.
  const ritmoTotal = terminadas / Math.max(VENTANA_MINIMA, diasTranscurridos);
  const ritmoDia = salen > 0 ? Math.min(salen / ventana, ritmoTotal) : ritmoTotal;
  const diasFaltan = restantes === 0 ? 0 : ritmoDia > 0 ? Math.min(MAX_PROYECCION_DIAS, Math.ceil(restantes / ritmoDia)) : null;
  const fechaEstimada = diasFaltan !== null ? sumarDias(hoy, diasFaltan) : null;
  const crece = entran > salen;
  const terminado = total > 0 && restantes === 0;
  const fechaUltimoCierre = tareas.reduce((max, t) => (t.fecha_completada && t.fecha_completada > max ? t.fecha_completada : max), '');

  // Lo mejor que está pasando, siempre con datos reales: la recta es prudente y este mensaje anima.
  const cuantas = (e: Tarea['estado']) => tareas.filter((t) => t.estado === e).length;
  const n = (c: number) => `${c} ${c === 1 ? 'tarea' : 'tareas'}`;
  const diasSiSiguenAsi = salen > 0 ? Math.ceil(restantes / (salen / ventana)) : null;
  const animo = terminado
    ? `¡Lo lograron! ${total === 1 ? 'La tarea se terminó' : `Las ${total} tareas se terminaron`} el ${fechaLarga(fechaUltimoCierre)}.`
    : diasSiSiguenAsi !== null && diasFaltan !== null && diasSiSiguenAsi < diasFaltan
      ? `¡Van más rápido que antes! Si siguen así, podrían terminar el ${fechaLarga(sumarDias(hoy, diasSiSiguenAsi))}.`
      : salen > 0
        ? `¡Buen ritmo! ${n(salen)} ${salen === 1 ? 'terminada' : 'terminadas'} en los últimos ${ventana} días.`
        : terminadas * 2 >= total
          ? `¡Ya van por la mitad o más! ${terminadas} de ${total} terminadas.`
          : cuantas('en revisión') > 0
            ? `¡Ya casi! ${n(cuantas('en revisión'))} en revisión, a un paso de terminar.`
            : cuantas('en producción') > 0
              ? `¡Ya arrancaron! ${n(cuantas('en producción'))} en marcha.`
              : terminadas > 0
                ? `Ya llevan ${n(terminadas)} ${terminadas === 1 ? 'terminada' : 'terminadas'}. ¡A por la siguiente!`
                : 'Todo listo para empezar. ¡A por la primera tarea!';

  if (total === 0) {
    return <p className="text-sm text-muted">{general ? 'El proyecto todavía no tiene tareas.' : 'Este backlog todavía no tiene tareas.'}</p>;
  }

  const etiqueta = (x: number) => fechaCorta(sumarDias(primera, x));
  const ejes = (max: number) => ({
    x: {
      type: 'linear' as const,
      min: 0,
      max,
      border: { display: false },
      grid: { display: false },
      ticks: {
        stepSize: Math.max(1, Math.ceil(max / 6)),
        color: TINTA_SUAVE,
        font: { size: 11 },
        callback: (v: string | number) => (Number.isInteger(v) ? etiqueta(Number(v)) : ''),
      },
    },
    // Al revés: 0 restantes es el tope. Cada tarea nueva baja la línea y cada terminada la sube.
    y: {
      reverse: true,
      grace: '10%',
      beginAtZero: true,
      border: { display: false },
      grid: { color: REJILLA },
      ticks: { precision: 0, color: TINTA_SUAVE, font: { size: 11 }, padding: 8, maxTicksLimit: 6 },
    },
  });
  const tituloTooltip = (items: { parsed: { x: number | null } }[]) => etiqueta(Math.round(items[0].parsed.x ?? 0));
  const puntos = (ys: number[]) => ys.map((y, x) => ({ x, y }));

  // Proyección: al ritmo actual, la línea sube hasta 0 restantes.
  const xFin = diasFaltan !== null && diasFaltan > 0 ? idxHoy + diasFaltan : idxHoy;
  const hayProyeccion = xFin > idxHoy;

  return (
    <section>
      <div className="mb-5 flex flex-wrap items-end justify-between gap-x-8 gap-y-3">
        <div>
          <h3 className="text-sm font-semibold text-text">{backlog.nombre}</h3>
          <div className="mt-1.5 flex items-baseline gap-1.5">
            <span className="text-3xl font-bold tabular-nums text-text">{restantes}</span>
            <span className="text-sm text-muted">
              tareas restantes · {terminadas} de {total} terminadas
            </span>
          </div>
        </div>
        <dl className="flex gap-8 text-right">
          <Dato titulo="Entran" valor={`${porSemana(entran).toFixed(1)} / semana`} />
          <Dato titulo="Salen" valor={`${porSemana(salen).toFixed(1)} / semana`} />
          {terminado ? (
            <Dato titulo="Terminado" valor={fechaCorta(fechaUltimoCierre)} tono="text-green-300" />
          ) : (
            <Dato
              titulo="Cierre estimado"
              valor={
                diasFaltan === MAX_PROYECCION_DIAS
                  ? 'Más de un año'
                  : fechaEstimada
                    ? `${fechaLarga(fechaEstimada)} · en ${diasFaltan} ${diasFaltan === 1 ? 'día' : 'días'}`
                    : 'Al terminar la primera tarea'
              }
            />
          )}
        </dl>
      </div>

      {!terminado && <PorEstado tareas={tareas} />}

      <div style={{ height: 320 }}>
        <Line
          key={backlog.id}
          data={enLienzo<ChartData<'line', { x: number; y: number }[]>>({
            datasets: [
              {
                label: 'Restantes',
                // Sale de 0 (la meta) y baja hasta las tareas del primer día.
                data: [{ x: 0, y: 0 }, ...puntos(restantesSerie)],
                borderColor: VERDE,
                backgroundColor: degradado('34,197,94', 0.22),
                fill: 'start',
                borderWidth: 2.5,
                // Que el borde no corte la línea ni el punto de hoy.
                clip: 6,
                stepped: 'before',
                pointRadius: (c: ScriptableContext<'line'>) => (c.dataIndex === idxHoy + 1 ? 5 : 0),
                pointBackgroundColor: VERDE,
                pointBorderColor: 'rgb(var(--c-surface))',
                pointBorderWidth: 2,
                pointHoverRadius: 4,
                pointHoverBackgroundColor: VERDE,
              },
              ...(hayProyeccion
                ? [
                    {
                      label: 'Proyección',
                      clip: false as const,
                      data: [
                        { x: idxHoy, y: restantes },
                        { x: xFin, y: 0 },
                      ],
                      borderColor: 'rgba(34,197,94,0.8)',
                      borderDash: [6, 5],
                      borderWidth: 2,
                      pointRadius: [0, 5],
                      pointBackgroundColor: 'rgb(var(--c-surface))',
                      pointBorderColor: VERDE,
                      pointBorderWidth: 2,
                      pointHoverRadius: 0,
                      fill: false,
                    },
                  ]
                : []),
            ],
          })}
          plugins={[
            lineaMeta(hayProyeccion ? idxHoy : null),
            lineaHoy(hayProyeccion ? idxHoy : null),
            etiquetaFin(hayProyeccion && fechaEstimada && diasFaltan !== MAX_PROYECCION_DIAS ? `Fin estimado: ${fechaLarga(fechaEstimada)}` : null),
          ]}
          options={enLienzo<ChartOptions<'line'>>({
            maintainAspectRatio: false,
            parsing: false,
            layout: { padding: { top: 20, right: 12 } },
            interaction: { mode: 'nearest', axis: 'x', intersect: false },
            plugins: {
              legend: { display: false },
              tooltip: {
                ...tooltip,
                filter: (item) => item.dataset.label !== 'Proyección' && item.dataIndex > 0,
                displayColors: false,
                callbacks: { title: tituloTooltip, label: (item) => `Restantes: ${item.parsed.y} tareas` },
              },
            },
            scales: ejes(xFin),
          })}
        />
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Leyenda
          items={[
            { nombre: 'Restantes', estilo: { background: VERDE, height: 3 } },
            ...(hayProyeccion
              ? [{ nombre: 'Proyección', estilo: { backgroundImage: 'repeating-linear-gradient(90deg, rgba(34,197,94,0.75) 0 2px, transparent 2px 6px)', height: 2 } }]
              : []),
          ]}
        />
        <div className="mt-3 text-right">
          <p className="flex items-center justify-end gap-1.5 text-sm font-medium text-green-300">
            <IconoEnLinea nombre={terminado ? 'check' : 'avance'} sinColor />
            {animo}
          </p>
          {crece && !terminado && hayProyeccion && (
            <p className="mt-0.5 text-xs text-faint">Están entrando más tareas de las que se terminan: la fecha se puede mover.</p>
          )}
        </div>
      </div>
    </section>
  );
}
