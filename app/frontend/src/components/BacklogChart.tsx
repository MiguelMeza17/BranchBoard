import { Line } from 'react-chartjs-2';
import type { ChartData, ChartOptions, ScriptableContext } from 'chart.js';
import { enLienzo } from '../lib/charts';
import { estimarDias } from '../lib/estimacion';
import { useTema } from '../lib/tema';
import { ESTADOS, type Sprint, type Tarea } from '../types';
import { estadoMeta } from '../lib/ui';
import { IconoEnLinea } from './Icono';
import { MARGEN_META, REJILLA, TINTA, TINTA_SUAVE, VERDE, ejeFechas, etiquetaFin, fechaCorta, hoyLocal, fechaLarga, lineaHoy, lineaMeta, listarDias, sumarDias, textoCierre, textoTareas } from './BurndownChart';

// Avance de un backlog (sin fecha de fin). "Entran" y "Salen" se miden con las últimas 4 semanas, o con los
// días que lleve si empezó hace menos (mínimo una semana). La fecha sale de `lib/estimacion.ts`.
const VENTANA_DIAS = 28;
const VENTANA_MINIMA = 7;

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
  const hoy = hoyLocal();
  const primera = tareas.reduce((min, t) => (t.fecha_creacion < min ? t.fecha_creacion : min), tareas[0]?.fecha_creacion ?? backlog.fecha_inicio);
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
  const { dias: diasFaltan, inicial } = estimarDias(tareas, hoy);
  const fechaEstimada = sumarDias(hoy, diasFaltan);
  const crece = entran > salen;
  const terminado = total > 0 && restantes === 0;
  const fechaUltimoCierre = tareas.reduce((max, t) => (t.fecha_completada && t.fecha_completada > max ? t.fecha_completada : max), '');

  // Lo mejor que está pasando, siempre con datos reales: la recta es prudente y este mensaje anima.
  const cuantas = (e: Tarea['estado']) => tareas.filter((t) => t.estado === e).length;
  const n = (c: number) => `${c} ${c === 1 ? 'tarea' : 'tareas'}`;
  const diasSiSiguenAsi = salen > 0 ? Math.ceil(restantes / (salen / ventana)) : null;
  const animo = terminado
    ? `¡Lo lograron! ${total === 1 ? 'La tarea se terminó' : `Las ${total} tareas se terminaron`} el ${fechaLarga(fechaUltimoCierre)}.`
    : diasSiSiguenAsi !== null && diasSiSiguenAsi < diasFaltan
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
  const ejes = (max: number, xHoy: number | null) => ({
    x: ejeFechas(primera, max, xHoy),
    // Al revés: 0 restantes es el tope. Cada tarea nueva baja la línea y cada terminada la sube.
    y: {
      reverse: true,
      grace: '10%',
      beginAtZero: true,
      border: { display: false },
      grid: { color: REJILLA },
      ticks: { precision: 0, color: TINTA_SUAVE, font: { size: 11 }, padding: 8, maxTicksLimit: 6, callback: textoTareas },
    },
  });
  const tituloTooltip = (items: { parsed: { x: number | null } }[]) => etiqueta(Math.round(items[0].parsed.x ?? 0));
  const puntos = (ys: number[]) => ys.map((y, x) => ({ x, y }));

  // Proyección: la línea sube hasta 0 restantes el día estimado.
  const xFin = idxHoy + diasFaltan;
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
              valor={textoCierre(fechaEstimada, diasFaltan)}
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
                label: 'Tareas que faltan',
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
                      // Deja ver entero el círculo del final.
                      clip: 8,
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
            lineaMeta,
            lineaHoy(hayProyeccion ? idxHoy : null),
            etiquetaFin(hayProyeccion ? textoCierre(fechaEstimada, diasFaltan) : null),
          ]}
          options={enLienzo<ChartOptions<'line'>>({
            maintainAspectRatio: false,
            parsing: false,
            layout: { padding: { top: 4, right: MARGEN_META } },
            interaction: { mode: 'nearest', axis: 'x', intersect: false },
            plugins: {
              legend: { display: false },
              tooltip: {
                ...tooltip,
                filter: (item) => item.dataset.label !== 'Proyección' && item.dataIndex > 0,
                displayColors: false,
                callbacks: { title: tituloTooltip, label: (item) => `Tareas que faltan: ${item.parsed.y}` },
              },
            },
            scales: ejes(xFin, hayProyeccion ? idxHoy : null),
          })}
        />
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Leyenda
          items={[
            { nombre: 'Tareas que faltan', estilo: { background: VERDE, height: 3 } },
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
          {inicial && !terminado && (
            <p className="mt-0.5 text-xs text-faint">Fecha aproximada: se ajustará a su ritmo cuando terminen la primera tarea.</p>
          )}
          {crece && !terminado && !inicial && (
            <p className="mt-0.5 text-xs text-faint">Están entrando más tareas de las que se terminan: la fecha se puede mover.</p>
          )}
        </div>
      </div>
    </section>
  );
}
