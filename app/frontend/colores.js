// Colores de la app en cada modo (oscuro, claro). Tailwind los convierte en variables CSS, así cambiar de
// modo es solo cambiar `data-tema` en <html>. En estilos en línea: `var(--t-azul)` o `rgb(var(--c-surface))`.
import paleta from 'tailwindcss/colors.js';

const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(' ');

// Superficies, texto y estados: como canales, para que Tailwind les pueda poner transparencia.
const CANALES = {
  bg: ['#0e1016', '#f3f4f8'],
  surface: ['#161922', '#ffffff'],
  'surface-2': ['#1d212c', '#f3f5f9'],
  'surface-3': ['#252a37', '#e7eaf1'],
  tarjeta: ['#1d212c', '#ffffff'],
  border: ['#2b313f', '#dce0e9'],
  'border-strong': ['#3a4252', '#bcc4d3'],
  text: ['#e7e9ee', '#1a1f2e'],
  muted: ['#9aa2b1', '#4d566a'],
  faint: ['#6b7385', '#697286'],
  circulo: ['#ffffff', '#78829a'],
  primary: ['#6366f1', '#5254e0'],
  'primary-hover': ['#7c80f5', '#4042c4'],
  accent: ['#2dd4bf', '#0f8a7e'],
  todo: ['#64748b', '#64748b'],
  prod: ['#f59e0b', '#d97706'],
  review: ['#a855f7', '#9333ea'],
  done: ['#22c55e', '#16a34a'],
  danger: ['#ef4444', '#dc2626'],
  warn: ['#eab308', '#a16207'],
  brillo: ['#ffffff', '#5254e0'],
};

// Tipos de tarea, estados, ramas y gráficas. En claro son más oscuros: sobre blanco no se leían.
const TONOS = {
  azul: ['#60a5fa', '#2563eb'],
  rosa: ['#f472b6', '#db2777'],
  violeta: ['#c084fc', '#9333ea'],
  naranja: ['#fb923c', '#c2410c'],
  esmeralda: ['#34d399', '#047857'],
  cian: ['#22d3ee', '#0e7490'],
  amarillo: ['#facc15', '#a16207'],
  lima: ['#a3e635', '#4d7c0f'],
  rojo: ['#f87171', '#dc2626'],
  coral: ['#fb7185', '#e11d48'],
  ambar: ['#f59e0b', '#b45309'],
  morado: ['#a855f7', '#9333ea'],
  verde: ['#22c55e', '#15803d'],
  'verde-claro': ['#86efac', '#15803d'],
  turquesa: ['#2dd4bf', '#0f766e'],
  pizarra: ['#cbd5e1', '#475569'],
  gris: ['#64748b', '#64748b'],
  'gris-claro': ['#94a3b8', '#64748b'],
  apagado: ['#475569', '#94a3b8'],
  ideal: ['#5b6375', '#8b94a7'],
  nodo: ['#475063', '#aab3c4'],
  flotante: ['#1b1f2a', '#f7f8fb'],
  'nivel-0': ['#1e2530', '#e7eaf1'],
  'nivel-1': ['#1e3a2a', '#bbf0cd'],
  'nivel-2': ['#1f6b3f', '#6fd896'],
  'nivel-3': ['#22a35a', '#2fae62'],
  'nivel-4': ['#4ade80', '#15803d'],
};

const OTROS = {
  '--col-prod': ['rgba(245,158,11,0.1)', 'rgba(245,158,11,0.035)'],
  '--col-prod-borde': ['rgba(245,158,11,0.3)', 'rgba(245,158,11,0.2)'],
  '--primary-soft': ['rgba(99,102,241,0.14)', 'rgba(82,84,224,0.11)'],
  '--accent-soft': ['rgba(45,212,191,0.14)', 'rgba(15,138,126,0.12)'],
  '--danger-soft': ['rgba(239,68,68,0.14)', 'rgba(220,38,38,0.1)'],
  '--rejilla': ['rgba(43,49,63,0.55)', '#e3e6ee'],
  '--esqueleto': ['rgba(255,255,255,0.05)', 'rgba(23,30,50,0.06)'],
  '--fondo-entrada': [
    'radial-gradient(circle at 50% 38%, #1a1f2b 0%, #0e1016 70%)',
    'radial-gradient(circle at 50% 38%, #ffffff 0%, #f3f4f8 70%)',
  ],
  '--sombra-titulo': ['0.9', '0.08'],
  '--sombra-card': [
    '0 1px 2px rgba(0,0,0,0.4), 0 2px 8px rgba(0,0,0,0.25)',
    '0 1px 2px rgba(23,30,50,0.06), 0 2px 8px rgba(23,30,50,0.05)',
  ],
  '--sombra-pop': ['0 12px 40px rgba(0,0,0,0.5)', '0 12px 40px rgba(23,30,50,0.18)'],
};

// Los textos de colores (`text-red-300`…) usan los tonos claros de Tailwind; en modo claro se invierten.
const FAMILIAS = [
  'red', 'amber', 'green', 'yellow', 'sky', 'violet', 'slate', 'orange', 'indigo', 'fuchsia', 'cyan', 'teal',
  'emerald', 'blue', 'rose', 'purple', 'pink', 'lime',
];
const INVERTIDOS = { 100: 900, 200: 800, 300: 700, 400: 600 };

const variables = (modo) => ({
  ...Object.fromEntries(Object.entries(CANALES).map(([n, v]) => [`--c-${n}`, rgb(v[modo])])),
  ...Object.fromEntries(Object.entries(TONOS).map(([n, v]) => [`--t-${n}`, v[modo]])),
  ...Object.fromEntries(Object.entries(OTROS).map(([n, v]) => [n, v[modo]])),
  ...Object.fromEntries(
    FAMILIAS.flatMap((f) =>
      Object.entries(INVERTIDOS).map(([tono, claro]) => [`--p-${f}-${tono}`, rgb(paleta[f][modo ? claro : tono])])
    )
  ),
});

export const variablesDeTema = { ':root': variables(0), "[data-tema='claro']": variables(1) };

const canal = (nombre) => `rgb(var(--${nombre}) / <alpha-value>)`;
const c = (nombre) => canal(`c-${nombre}`);

export const coloresTailwind = {
  ...Object.fromEntries(
    FAMILIAS.map((f) => [f, Object.fromEntries(Object.keys(INVERTIDOS).map((t) => [t, canal(`p-${f}-${t}`)]))])
  ),
  ...Object.fromEntries(
    ['bg', 'surface', 'surface-2', 'surface-3', 'tarjeta', 'border', 'border-strong', 'text', 'muted', 'faint',
      'circulo', 'todo', 'prod', 'review', 'done', 'warn'].map((n) => [n, c(n)])
  ),
  primary: { DEFAULT: c('primary'), hover: c('primary-hover'), soft: 'var(--primary-soft)' },
  accent: { DEFAULT: c('accent'), soft: 'var(--accent-soft)' },
  danger: { DEFAULT: c('danger'), soft: 'var(--danger-soft)' },
};
