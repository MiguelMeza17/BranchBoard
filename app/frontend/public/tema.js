// Antes de pintar nada: pone el modo guardado para que no haya un destello del otro. Misma regla que
// src/lib/tema.ts. Va en archivo aparte porque la app no permite código dentro del HTML (CSP).
(function () {
  var p = null;
  try {
    p = localStorage.getItem('branchboard:tema');
  } catch (e) {}
  var claro = p === 'claro' || (p === 'sistema' && !matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.tema = claro ? 'claro' : 'oscuro';
})();
