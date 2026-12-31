import { coloresTailwind, variablesDeTema } from './colores.js';

/** @type {import('tailwindcss').Config} */
export default {
  content: ['./index.html', './src/**/*.{ts,tsx}'],
  theme: {
    extend: {
      colors: coloresTailwind,
      borderRadius: {
        xl: '14px',
        '2xl': '18px',
      },
      boxShadow: {
        card: 'var(--sombra-card)',
        pop: 'var(--sombra-pop)',
        'edit-pending': '0 4px 0 -1px rgba(234,179,8,0.9), 0 8px 18px rgba(234,179,8,0.25)',
      },
      fontFamily: {
        sans: ['Inter', 'Segoe UI', 'system-ui', 'sans-serif'],
        mono: ['JetBrains Mono', 'Consolas', 'monospace'],
      },
      keyframes: {
        'fade-in': { '0%': { opacity: 0 }, '100%': { opacity: 1 } },
        'scale-in': {
          '0%': { opacity: 0, transform: 'translateY(6px) scale(0.98)' },
          '100%': { opacity: 1, transform: 'translateY(0) scale(1)' },
        },
        'slide-in': {
          '0%': { opacity: 0, transform: 'translateX(12px)' },
          '100%': { opacity: 1, transform: 'translateX(0)' },
        },
      },
      animation: {
        'fade-in': 'fade-in 0.18s ease-out',
        'scale-in': 'scale-in 0.16s cubic-bezier(0.16,1,0.3,1)',
        'slide-in': 'slide-in 0.2s ease-out',
      },
    },
  },
  plugins: [({ addBase }) => addBase(variablesDeTema)],
};
