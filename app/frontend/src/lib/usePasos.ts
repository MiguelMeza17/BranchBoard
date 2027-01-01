import { useEffect, useRef, useState } from 'react';

/** Deshacer: `antes()` guarda cómo estaba al empezar cada cambio. `clave`: al cambiar de archivo se olvida. */
export function usePasos<T>(valor: T, cambiar: (v: T) => void, clave: string) {
  const pila = useRef<T[]>([]);
  const [hay, setHay] = useState(false);
  useEffect(() => {
    pila.current = [];
    setHay(false);
  }, [clave]);
  return {
    hay,
    antes: () => {
      pila.current.push(valor);
      setHay(true);
    },
    deshacer: () => {
      if (!pila.current.length) return;
      cambiar(pila.current.pop()!);
      setHay(pila.current.length > 0);
    },
  };
}
export type Pasos = Pick<ReturnType<typeof usePasos>, 'antes'>;
