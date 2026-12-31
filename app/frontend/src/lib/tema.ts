import { flushSync } from 'react-dom';
import { create } from 'zustand';

// Modo claro u oscuro de este equipo. Los colores están en `colores.js`; aquí solo se elige cuál va en
// <html data-tema>. `public/tema.js` hace lo mismo antes de la primera pintada.
export type Tema = 'oscuro' | 'claro';
export type PreferenciaTema = Tema | 'sistema';

const CLAVE = 'branchboard:tema';
const delSistema = (): MediaQueryList | null =>
  typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-color-scheme: dark)') : null;

function leer(): PreferenciaTema {
  try {
    const p = window.localStorage.getItem(CLAVE);
    return p === 'claro' || p === 'sistema' ? p : 'oscuro';
  } catch {
    return 'oscuro';
  }
}

export function temaDe(p: PreferenciaTema, sistemaOscuro: boolean): Tema {
  if (p !== 'sistema') return p;
  return sistemaOscuro ? 'oscuro' : 'claro';
}

const calcular = (p: PreferenciaTema) => temaDe(p, delSistema()?.matches ?? true);

export const useTema = create<{ preferencia: PreferenciaTema; tema: Tema }>(() => {
  const preferencia = leer();
  return { preferencia, tema: calcular(preferencia) };
});

function aplicar(preferencia: PreferenciaTema) {
  const tema = calcular(preferencia);
  document.documentElement.dataset.tema = tema;
  useTema.setState({ preferencia, tema });
}

/** Cambia el modo fundiendo la pantalla vieja con la nueva (0,25 s). Sin animación si el sistema pide menos movimiento. */
function fundir(preferencia: PreferenciaTema) {
  const quieto = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
  if (calcular(preferencia) === useTema.getState().tema || quieto || !document.startViewTransition) {
    aplicar(preferencia);
    return;
  }
  // `flushSync`: la transición fotografía la pantalla al volver, así que React ya tiene que haber pintado.
  document.startViewTransition(() => flushSync(() => aplicar(preferencia)));
}

export function elegirTema(preferencia: PreferenciaTema) {
  try {
    window.localStorage.setItem(CLAVE, preferencia);
  } catch {
    // Sin almacenamiento: vale hasta cerrar la app.
  }
  fundir(preferencia);
}

/** Sigue a Windows mientras la preferencia sea "sistema". */
export function seguirSistema() {
  aplicar(useTema.getState().preferencia);
  delSistema()?.addEventListener('change', () => {
    if (useTema.getState().preferencia === 'sistema') fundir('sistema');
  });
}

/** El color con transparencia (dos cifras hexadecimales), también si es una variable CSS. */
export const conAlfa = (color: string, alfa: string) =>
  `color-mix(in srgb, ${color} ${((parseInt(alfa, 16) / 255) * 100).toFixed(1)}%, transparent)`;
