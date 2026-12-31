import {
  Chart as ChartJS,
  ArcElement,
  Tooltip,
  Legend,
  CategoryScale,
  LinearScale,
  PointElement,
  LineElement,
  BarElement,
  Filler,
  Title,
} from 'chart.js';

// Register once, shared by all chart pages.
ChartJS.register(
  ArcElement,
  Tooltip,
  Legend,
  CategoryScale,
  LinearScale,
  PointElement,
  LineElement,
  BarElement,
  Filler,
  Title
);

ChartJS.defaults.font.family = "'Inter', 'Segoe UI', system-ui, sans-serif";

const EN_CSS = /rgb\(var\((--[\w-]+)\)\)|var\((--[\w-]+)\)/g;

/** Las gráficas se pintan en un lienzo, que no entiende variables CSS: las cambia por su color de este modo. */
export function enLienzo<T>(valor: T): T {
  const css = getComputedStyle(document.documentElement);
  const color = (texto: string) =>
    texto.replace(EN_CSS, (_, canales?: string, tono?: string) =>
      canales ? `rgb(${css.getPropertyValue(canales).trim()})` : css.getPropertyValue(tono!).trim()
    );
  const pasar = (v: unknown): unknown => {
    if (typeof v === 'string') return v.includes('var(') ? color(v) : v;
    if (Array.isArray(v)) return v.map(pasar);
    if (v && Object.getPrototypeOf(v) === Object.prototype)
      return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, pasar(x)]));
    return v;
  };
  ChartJS.defaults.color = color('rgb(var(--c-muted))');
  ChartJS.defaults.borderColor = color('var(--rejilla)');
  return pasar(valor) as T;
}

export { ChartJS };
