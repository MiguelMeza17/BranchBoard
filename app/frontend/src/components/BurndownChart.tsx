import { Line } from 'react-chartjs-2';
import type { Chart, ChartOptions, Scale, Plugin, ScriptableContext } from 'chart.js';
import { enLienzo } from '../lib/charts';
import { useTema } from '../lib/tema';
import { MAX_ESTIMACION_DIAS, estimarDias } from '../lib/estimacion';
import type { Sprint, Tarea } from '../types';
import { IconoEnLinea } from './Icono';

// Colores del gráfico (mismos que el resto de la app: verde = avance, gris = el sprint con que se compara).
export const VERDE = 'var(--t-verde)';
const GRIS_COMPARAR = 'rgba(154,162,177,0.75)';
export const TINTA = 'rgb(var(--c-muted))';
export const TINTA_SUAVE = 'rgb(var(--c-faint))';
export const REJILLA = 'var(--rejilla)';

const MESES = ['ene', 'feb', 'mar', 'abr', 'may', 'jun', 'jul', 'ago', 'sep', 'oct', 'nov', 'dic'];
export const fechaCorta = (dia: string) => {
  const [, m, d] = dia.split('-').map(Number);
  return `${d} ${MESES[m - 1]}`;
};

// "7 de enero": con el mes completo no se confunde con una cantidad de días.
export const fechaLarga = (iso: string) =>
  new Date(`${iso}T12:00:00`).toLocaleDateString('es', { day: 'numeric', month: 'long' });

/** "22 de enero · en 22 días", contados desde hoy. */
export const textoCierre = (fecha: string, dias: number) =>
  dias >= MAX_ESTIMACION_DIAS ? 'Más de un año' : `${fechaLarga(fecha)} · en ${dias} ${dias === 1 ? 'día' : 'días'}`;

/** Fecha y días que faltan, junto al círculo donde la proyección llega a 0. `cierre`: lo que da `textoCierre`. */
export const etiquetaFin = (cierre: string | null): Plugin<'line'> => ({
  id: 'etiquetaFin',
  afterDatasetsDraw(chart: Chart) {
    const serie = (label: string) => chart.getDatasetMeta(chart.data.datasets.findIndex((d) => d.label === label))?.data ?? [];
    const punto = serie('Proyección')[1];
    if (!cierre || !punto) return;
    const { ctx, chartArea: area } = chart;
    const arriba = chart.scales.y.getPixelForValue(0) + 12; // debajo de la meta, que está arriba del todo
    const real = serie('Tareas que faltan');
    ctx.save();
    ctx.font = '600 12px Inter, sans-serif';
    const caja = (renglones: string[], lado: 'derecha' | 'izquierda') => {
      const ancho = Math.max(...renglones.map((r) => ctx.measureText(r).width)) + 14;
      const x = lado === 'derecha' ? punto.x - 8 : punto.x + 8 - ancho;
      return { renglones, x, ancho, alto: 6 + 16 * renglones.length };
    };
    const cabe = ({ x, ancho, alto }: ReturnType<typeof caja>, y: number) =>
      x >= area.left + 4 &&
      x + ancho <= area.right + MARGEN_META - 4 &&
      // Que no tape la línea verde.
      !real.some((b, i) => {
        const a = real[Math.max(0, i - 1)];
        return a.x < x + ancho && b.x > x && Math.min(a.y, b.y) < y + alto + 6 && Math.max(a.y, b.y) > y - 6;
      });
    const una = [`Fin estimado: ${cierre}`];
    const dos = [`Fin estimado: ${cierre.split(' · ')[0]}`, ...cierre.split(' · ').slice(1)];
    const opciones = [caja(una, 'derecha'), caja(una, 'izquierda'), caja(dos, 'derecha'), caja(dos, 'izquierda')];
    // Junto a la meta; si ahí tapa la línea verde, más abajo.
    let y = arriba;
    let elegida = opciones.find((o) => cabe(o, y));
    while (!elegida && y + 46 < area.bottom) {
      y += 8;
      elegida = opciones.find((o) => cabe(o, y));
    }
    if (!elegida) y = arriba;
    const { renglones, x: pedida, ancho, alto } = elegida ?? opciones[3];
    const x = Math.max(area.left + 4, pedida);
    // Con fondo: la proyección pasa por detrás y no tapa la fecha.
    ctx.fillStyle = enLienzo('var(--t-flotante)');
    ctx.strokeStyle = 'rgba(34,197,94,0.5)';
    ctx.beginPath();
    ctx.roundRect(x, y, ancho, alto, 6);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = enLienzo('var(--t-verde-claro)');
    ctx.textBaseline = 'middle';
    renglones.forEach((r, i) => ctx.fillText(r, x + 7, y + 11.5 + 16 * i));
    ctx.restore();
  },
});

/** Hoy según el reloj del equipo (`AAAA-MM-DD`): en hora universal, de noche ya sería mañana. */
export const hoyLocal = () => new Date().toLocaleDateString('sv-SE');

export function listarDias(inicio: string, fin: string): string[] {
  const dias: string[] = [];
  const cur = new Date(`${inicio}T00:00:00`);
  const end = new Date(`${fin}T00:00:00`);
  while (cur <= end) {
    dias.push(cur.toISOString().slice(0, 10));
    cur.setDate(cur.getDate() + 1);
  }
  return dias;
}

export function sumarDias(dia: string, n: number): string {
  const d = new Date(`${dia}T00:00:00`);
  d.setDate(d.getDate() + n);
  return d.toISOString().slice(0, 10);
}

interface Serie {
  dias: string[];
  total: number;
  burndown: number[];
  /** Posición del último día del sprint; `dias` puede seguir hasta hoy si ya venció, o hasta el cierre si cerró tarde. */
  ultimo: number;
  nPuntos: number;
  avance: number;
}

/** `seguir`: un sprint vencido que sigue abierto se muestra hasta hoy. */
function calcularSerie(sprint: Sprint, tareas: Tarea[], seguir = false): Serie {
  const hoy = hoyLocal();
  // Hasta dónde se muestra si se pasó de la fecha de fin.
  const real = sprint.cerrado ? sprint.fecha_cierre_real : seguir ? hoy : null;
  const dias = sprint.fecha_fin ? listarDias(sprint.fecha_inicio, real && real > sprint.fecha_fin ? real : sprint.fecha_fin) : [];
  const ultimo = sprint.fecha_fin ? listarDias(sprint.fecha_inicio, sprint.fecha_fin).length - 1 : 0;
  const total = tareas.length;
  const burndown = dias.map((dia) => total - tareas.filter((t) => t.fecha_completada && t.fecha_completada <= dia).length);

  // Días con datos reales: hasta hoy, o hasta el cierre si ya se cerró.
  const tope = sprint.cerrado && sprint.fecha_cierre_real ? sprint.fecha_cierre_real : hoy;
  const nPuntos = dias.filter((d) => d <= tope).length;

  const avance = total > 0 && nPuntos > 0 ? (total - burndown[nPuntos - 1]) / total : 0;

  return { dias, ultimo, total, burndown, nPuntos, avance };
}

// Línea vertical "Hoy" (solo con el sprint en curso).
export const lineaHoy = (x: number | null): Plugin<'line'> => ({
  id: 'lineaHoy',
  afterDatasetsDraw(chart: Chart) {
    if (x === null) return;
    const { ctx, chartArea, scales } = chart;
    const px = scales.x.getPixelForValue(x);
    ctx.save();
    ctx.strokeStyle = 'rgba(154,162,177,0.45)';
    ctx.lineWidth = 1;
    ctx.setLineDash([3, 4]);
    ctx.beginPath();
    ctx.moveTo(px, chartArea.top);
    ctx.lineTo(px, chartArea.bottom);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.fillStyle = enLienzo(TINTA);
    ctx.font = "600 11px 'Inter', 'Segoe UI', system-ui, sans-serif";
    ctx.textAlign = 'center';
    ctx.fillText('Hoy', px, chartArea.top - 16);
    ctx.restore();
  },
});

/** Días entre rayitas para que queden separadas: 1, 7 o 28. */
const pasoRayitas = (pxPorDia: number) => (pxPorDia >= 5 ? 1 : pxPorDia * 7 >= 5 ? 7 : 28);

// Raya de la meta: 0 tareas restantes. Blanca; en el modo claro, del color del texto para que se vea.
export const lineaMeta: Plugin<'line'> = {
  id: 'lineaMeta',
  beforeDatasetsDraw(chart: Chart) {
    const { ctx, chartArea, scales } = chart;
    const y = scales.y.getPixelForValue(0);
    const color = document.documentElement.dataset.tema === 'claro' ? enLienzo('rgb(var(--c-text))') : '#ffffff';
    ctx.save();
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(chartArea.left, y);
    ctx.lineTo(chartArea.right, y);
    ctx.stroke();
    // Rayitas como de regla: una por día (o por semana si no caben) y más larga donde va una fecha.
    const { min, max } = scales.x;
    const paso = pasoRayitas((chartArea.right - chartArea.left) / Math.max(1, max - min));
    const rayita = (x: number, alto: number, alfa: number) => {
      const px = scales.x.getPixelForValue(x);
      ctx.globalAlpha = alfa;
      ctx.beginPath();
      ctx.moveTo(px, y);
      ctx.lineTo(px, y - alto);
      ctx.stroke();
    };
    ctx.lineWidth = 1;
    for (let x = min; x <= max; x += paso) rayita(x, 4, 0.4);
    for (const { value } of scales.x.ticks) rayita(value, 7, 0.85);
    ctx.globalAlpha = 1;
    ctx.fillStyle = color;
    ctx.font = "600 11px 'Inter', 'Segoe UI', system-ui, sans-serif";
    // Al final de la raya: encima van las fechas.
    ctx.textBaseline = 'middle';
    ctx.fillText('Meta', chartArea.right + 10, y);
    ctx.restore();
  },
};

/** Espacio a la derecha para «Meta». */
export const MARGEN_META = 42;

/** Fechas del eje, arriba y a la altura de «Hoy»: siempre día y mes. Se quitan las que chocarían con «Hoy». */
export const ejeFechas = (primera: string, max: number, xHoy: number | null, nombre?: (x: number) => string) => {
  const marcas = (ancho: number) => {
    const caben = Math.max(2, Math.floor(ancho / 80));
    // Múltiplo de las rayitas, para que cada fecha caiga sobre una.
    const paso = pasoRayitas(ancho / Math.max(1, max));
    const cada = Math.max(1, Math.ceil(max / caben / paso) * paso);
    const xs: number[] = [];
    for (let x = 0; x <= max; x += cada) xs.push(x);
    return xs.filter((x) => xHoy === null || (Math.abs(x - xHoy) / Math.max(1, max)) * ancho > 42);
  };
  const texto = (x: number) => (nombre ? nombre(x) : fechaCorta(sumarDias(primera, x)));
  return {
    type: 'linear' as const,
    position: 'top' as const,
    min: 0,
    max,
    border: { display: false },
    grid: { display: false },
    afterBuildTicks: (eje: Scale) => {
      eje.ticks = marcas(Math.max(120, eje.chart.width - 130)).map((value) => ({ value }));
    },
    ticks: { autoSkip: false, maxRotation: 0, padding: 6, color: TINTA_SUAVE, font: { size: 11 }, callback: (v: string | number) => texto(Number(v)) },
  };
};

export const textoTareas = (v: string | number) => (Number(v) === 0 ? '0' : `${v} ${Number(v) === 1 ? 'tarea' : 'tareas'}`);

export function BurndownChart({
  sprint,
  tareas,
  contexto = 'avance',
  comparar,
}: {
  sprint: Sprint;
  tareas: Tarea[];
  contexto?: 'avance' | 'reporte';
  comparar?: { sprint: Sprint; tareas: Tarea[] };
}) {
  // Vuelve a pintar el lienzo al cambiar de modo.
  useTema((s) => s.tema);
  const s = calcularSerie(sprint, tareas, contexto === 'avance');
  const comp = comparar ? calcularSerie(comparar.sprint, comparar.tareas) : null;

  if (s.dias.length === 0) {
    return (
      <>
        <h3 className="mb-2 text-sm font-semibold text-text">{sprint.nombre}</h3>
        <p className="text-sm text-muted">Este sprint no tiene fechas — no se puede hacer la gráfica.</p>
      </>
    );
  }

  const { ultimo } = s;
  const idxHoy = s.nPuntos - 1;
  const restantes = s.nPuntos > 0 ? s.burndown[idxHoy] : s.total;
  const estima = contexto === 'avance' && !sprint.cerrado && restantes > 0;
  const enCurso = !sprint.cerrado && s.nPuntos > 0 && (s.nPuntos <= ultimo || estima);
  const vencido = enCurso && idxHoy > ultimo;
  // Sprint que todavía no empieza: no hay línea real, solo la proyección.
  const porEmpezar = !sprint.cerrado && s.nPuntos === 0;
  // Siempre hay fecha estimada, con las mismas reglas de General: sale de donde va la línea verde.
  const desde = Math.max(0, idxHoy);
  const hoy = hoyLocal();
  const estimacion = estima ? estimarDias(tareas, hoy) : null;
  const diaFin = estimacion ? desde + estimacion.dias : null;
  const fechaProyectada = diaFin !== null ? sumarDias(s.dias[0], diaFin) : null;
  // Desde hoy, también si el sprint no ha empezado.
  const diasFaltan = fechaProyectada ? listarDias(hoy, fechaProyectada).length - 1 : 0;
  const cierre = fechaProyectada && textoCierre(fechaProyectada, diasFaltan);
  const ultimoCierre = tareas.reduce((m, t) => (t.fecha_completada && t.fecha_completada > m ? t.fecha_completada : m), '');
  // Ya no hay nada que estimar: cuándo se terminó o se cerró.
  const final =
    s.total > 0 && restantes === 0 && ultimoCierre
      ? { titulo: 'Terminado', fecha: ultimoCierre }
      : sprint.cerrado && sprint.fecha_cierre_real
        ? { titulo: 'Cerrado', fecha: sprint.fecha_cierre_real }
        : null;
  const aTiempo = diaFin !== null && diaFin <= ultimo;

  let veredicto: { texto: string; nivel: 'bien' | 'mejora' | 'mal' } | null = null;
  if (contexto === 'reporte') {
    // Reporte: cómo terminó, sin proyecciones.
    veredicto =
      restantes === 0
        ? { nivel: 'bien', texto: `${sprint.nombre} terminó sus ${s.total} tareas${ultimoCierre ? ` el ${fechaCorta(ultimoCierre)}` : ''}.` }
        : { nivel: 'mal', texto: `${sprint.nombre} ${sprint.cerrado ? 'cerró' : 'llegó a su fecha de fin'} con ${restantes} de ${s.total} tareas sin terminar.` };
  } else if (porEmpezar) {
    veredicto = null;
  } else if (estimacion?.inicial) {
    veredicto = {
      nivel: aTiempo ? 'mejora' : 'mal',
      texto: 'Aún no han terminado ninguna tarea de este sprint. La fecha es aproximada.',
    };
  } else if (fechaProyectada && diasFaltan >= MAX_ESTIMACION_DIAS) {
    veredicto = { nivel: 'mal', texto: 'Al ritmo actual tardarían más de un año.' };
  } else if (fechaProyectada) {
    const f = fechaCorta(fechaProyectada);
    const limite = fechaCorta(s.dias[ultimo]);
    veredicto = {
      nivel: aTiempo ? 'bien' : 'mal',
      texto: aTiempo
        ? `Al ritmo actual se termina el ${f}, dentro del sprint.`
        : `Al ritmo actual se terminaría el ${f}, después del límite (${limite}).`,
    };
  } else if (s.total > 0 && restantes === 0) {
    veredicto = { nivel: 'bien', texto: `¡Lo lograron! Terminaron ${s.total === 1 ? 'la tarea' : `las ${s.total} tareas`} de este sprint.` };
  }
  if (veredicto?.nivel === 'mal' && comp && s.avance - comp.avance >= 0.15) {
    veredicto = {
      nivel: 'mejora',
      texto: `Mejor que ${comparar!.sprint.nombre} (de ${Math.round(comp.avance * 100)}% a ${Math.round(s.avance * 100)}% completado), ${contexto === 'reporte' ? `aunque quedaron ${restantes} de ${s.total} tareas sin terminar` : 'aunque todavía no alcanza para terminar a tiempo'}.`,
    };
  }

  // Eje X numérico (día del sprint, desde 0) para que la proyección cruce el 0 donde de verdad cae.
  const maxX = Math.max(s.dias.length - 1, diaFin ?? 0, comp ? comp.dias.length - 1 : 0);
  const puntos = (ys: number[], hasta: number) => ys.slice(0, hasta).map((y, x) => ({ x, y }));

  const relleno = (ctx: ScriptableContext<'line'>) => {
    const { chart } = ctx;
    if (!chart.chartArea) return 'transparent';
    const g = chart.ctx.createLinearGradient(0, chart.chartArea.top, 0, chart.chartArea.bottom);
    g.addColorStop(0, 'rgba(34,197,94,0.22)');
    g.addColorStop(1, 'rgba(34,197,94,0)');
    return g;
  };

  const hayProyeccion = diaFin !== null;
  const datasets = [
    // Sprint por empezar: sin serie real (no hay progreso), solo la proyección.
    ...(porEmpezar ? [] : [{
      label: 'Tareas que faltan',
      data: puntos(s.burndown, Math.max(1, s.nPuntos)),
      borderColor: VERDE,
      backgroundColor: relleno,
      fill: 'start' as const,
      borderWidth: 2.5,
      // Que el borde no corte la línea ni el punto de hoy.
      clip: 6,
      cubicInterpolationMode: 'monotone' as const,
      pointRadius: (c: ScriptableContext<'line'>) => (c.dataIndex === idxHoy ? 5 : 0),
      pointBackgroundColor: VERDE,
      pointBorderColor: 'rgb(var(--c-surface))',
      pointBorderWidth: 2,
      pointHoverRadius: 5,
      order: 1,
    }]),
    ...(hayProyeccion
      ? [
          {
            label: 'Proyección',
            data: [
              { x: desde, y: restantes },
              { x: diaFin, y: 0 },
            ],
            // Igual que en General: el círculo marca el día en que terminarían.
            clip: 8,
            borderColor: 'rgba(34,197,94,0.8)',
            borderDash: [6, 5],
            borderWidth: 2,
            pointRadius: [0, 5],
            pointBackgroundColor: 'rgb(var(--c-surface))',
            pointBorderColor: VERDE,
            pointBorderWidth: 2,
            pointHoverRadius: 0,
            fill: false,
            order: 2,
          },
        ]
      : []),
    ...(comp
      ? [
          {
            label: comparar!.sprint.nombre,
            data: puntos(comp.burndown, Math.max(1, comp.nPuntos)),
            borderColor: GRIS_COMPARAR,
            borderWidth: 1.5,
            cubicInterpolationMode: 'monotone' as const,
            pointRadius: 0,
            fill: false,
            order: 4,
          },
        ]
      : []),
  ];

  const leyenda = [
    ...(porEmpezar ? [] : [{ nombre: 'Tareas que faltan', estilo: { background: VERDE, height: 3 } }]),
    ...(hayProyeccion
      ? [{ nombre: 'Proyección', estilo: { backgroundImage: 'repeating-linear-gradient(90deg, rgba(34,197,94,0.75) 0 2px, transparent 2px 6px)', height: 2 } }]
      : []),
    ...(comp ? [{ nombre: comparar!.sprint.nombre, estilo: { background: GRIS_COMPARAR, height: 2 } }] : []),
  ];

  return (
    <>
      <div className="mb-5 flex flex-wrap items-end justify-between gap-x-8 gap-y-3">
        <div>
          <h3 className="text-sm font-semibold text-text">{sprint.nombre}</h3>
          <div className="mt-1.5 flex items-baseline gap-1.5">
            <span className="text-3xl font-bold tabular-nums text-text">{restantes}</span>
            <span className="text-sm text-muted">de {s.total} tareas restantes</span>
          </div>
        </div>
        <dl className="flex gap-8 text-right">
          <div>
            <dt className="text-[11px] uppercase tracking-wide text-faint">{porEmpezar ? 'Empieza' : vencido ? 'Venció' : enCurso ? 'Día' : 'Duración'}</dt>
            <dd className="mt-0.5 text-sm font-semibold tabular-nums text-text">
              {porEmpezar ? fechaCorta(s.dias[0]) : vencido ? fechaCorta(s.dias[ultimo]) : enCurso ? `${s.nPuntos} de ${s.dias.length}` : `${sprint.duracion_dias ?? s.dias.length} días`}
            </dd>
          </div>
          <div>
            <dt className="text-[11px] uppercase tracking-wide text-faint">Completado</dt>
            <dd className="mt-0.5 text-sm font-semibold tabular-nums text-text">{Math.round(s.avance * 100)}%</dd>
          </div>
          {final && (
            <div>
              <dt className="text-[11px] uppercase tracking-wide text-faint">{final.titulo}</dt>
              <dd className={`mt-0.5 text-sm font-semibold tabular-nums ${restantes === 0 ? 'text-green-300' : 'text-text'}`}>{fechaLarga(final.fecha)}</dd>
            </div>
          )}
          {cierre && (
            <div>
              <dt className="text-[11px] uppercase tracking-wide text-faint">Cierre estimado</dt>
              <dd className={`mt-0.5 text-sm font-semibold tabular-nums ${aTiempo ? 'text-green-300' : 'text-red-300'}`}>
                {cierre}
              </dd>
            </div>
          )}
        </dl>
      </div>

      <div style={{ height: 320 }}>
        <Line
          key={sprint.id}
          data={enLienzo({ datasets })}
          plugins={[lineaMeta, lineaHoy(enCurso ? idxHoy : null), etiquetaFin(cierre)]}
          options={enLienzo<ChartOptions<'line'>>({
            maintainAspectRatio: false,
            parsing: false,
            layout: { padding: { top: 4, right: MARGEN_META } },
            interaction: { mode: 'nearest', axis: 'x', intersect: false },
            plugins: {
              legend: { display: false },
              tooltip: {
                filter: (item) => item.dataset.label === 'Tareas que faltan' || item.dataset.label === comparar?.sprint.nombre,
                backgroundColor: 'var(--t-flotante)',
                borderColor: 'rgb(var(--c-border))',
                borderWidth: 1,
                titleColor: 'rgb(var(--c-text))',
                bodyColor: TINTA,
                padding: 10,
                cornerRadius: 8,
                displayColors: false,
                callbacks: {
                  title: (items) => {
                    const x = Math.round(items[0].parsed.x ?? 0);
                    return comp ? `Día ${x + 1}` : `${fechaCorta(sumarDias(s.dias[0], x))} · día ${x + 1}`;
                  },
                  label: (item) => `${item.dataset.label}: ${item.parsed.y}`,
                },
              },
            },
            scales: {
              x: ejeFechas(s.dias[0], maxX, enCurso ? idxHoy : null, comp ? (x) => `Día ${x + 1}` : undefined),
              // Al revés: 0 restantes es el tope, así terminar tareas sube la línea.
              y: {
                reverse: true,
                grace: '10%',
                beginAtZero: true,
                suggestedMax: s.total,
                border: { display: false },
                grid: { color: REJILLA },
                ticks: { precision: 0, color: TINTA_SUAVE, font: { size: 11 }, padding: 8, maxTicksLimit: 6, callback: textoTareas },
              },
            },
          })}
        />
      </div>

      <div className="mt-4 flex flex-wrap items-center justify-between gap-3">
        <ul className="flex flex-wrap items-center gap-5 text-xs text-muted">
          {leyenda.map((l) => (
            <li key={l.nombre} className="flex items-center gap-2">
              <span className="inline-block w-5 rounded-full" style={l.estilo} />
              {l.nombre}
            </li>
          ))}
        </ul>
        {veredicto && (
          <p
            className={`flex items-center gap-1.5 text-xs ${
              veredicto.nivel === 'bien' ? 'text-green-300' : veredicto.nivel === 'mejora' ? 'text-orange-300' : 'text-red-300'
            }`}
          >
            <IconoEnLinea
              nombre={veredicto.nivel === 'bien' ? 'check' : veredicto.nivel === 'mejora' ? 'avance' : 'alerta'}
              sinColor
            />
            {veredicto.texto}
          </p>
        )}
      </div>
    </>
  );
}
