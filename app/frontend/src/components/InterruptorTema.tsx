import type { ReactNode } from 'react';
import { elegirTema, useTema, type PreferenciaTema } from '../lib/tema';
import { Seccion } from './Seccion';
import './InterruptorTema.css';

function Trazo({ children }: { children: ReactNode }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </svg>
  );
}

const Sol = () => (
  <Trazo>
    <circle cx="12" cy="12" r="4" />
    <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
  </Trazo>
);
const Luna = () => (
  <Trazo>
    <path d="M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401" />
  </Trazo>
);

/** Cambia entre modo claro y oscuro. */
export function InterruptorTema({ className = 'inline-flex' }: { className?: string }) {
  const oscuro = useTema((s) => s.tema === 'oscuro');
  const etiqueta = oscuro ? 'Cambiar a modo claro' : 'Cambiar a modo oscuro';
  return (
    <button
      type="button"
      className={`interruptor-tema ${oscuro ? 'interruptor-tema--oscuro' : ''} ${className}`}
      onClick={() => elegirTema(oscuro ? 'claro' : 'oscuro')}
      aria-pressed={oscuro}
      aria-label={etiqueta}
      title={etiqueta}
    >
      <span className="interruptor-tema__pista" aria-hidden="true">
        <Sol />
        <Luna />
        {/* `key`: el ícono es nuevo en cada cambio y por eso vuelve a girar. */}
        <span className="interruptor-tema__pomo">{oscuro ? <Luna key="luna" /> : <Sol key="sol" />}</span>
      </span>
    </button>
  );
}

const OPCIONES: { id: PreferenciaTema; nombre: string }[] = [
  { id: 'oscuro', nombre: 'Oscuro' },
  { id: 'claro', nombre: 'Claro' },
  { id: 'sistema', nombre: 'Igual que Windows' },
];

/** Ajustes → Apariencia. */
export function SeccionApariencia() {
  const preferencia = useTema((s) => s.preferencia);
  return (
    <Seccion title="Apariencia">
      <div role="radiogroup" aria-label="Apariencia" className="flex flex-wrap gap-2">
        {OPCIONES.map((o) => (
          <label
            key={o.id}
            className={`cursor-pointer rounded-lg border px-3.5 py-2 text-sm font-medium transition focus-within:ring-2 focus-within:ring-primary ${
              preferencia === o.id
                ? 'border-primary bg-primary-soft text-text'
                : 'border-border text-muted hover:border-border-strong hover:text-text'
            }`}
          >
            <input
              type="radio"
              name="apariencia"
              className="sr-only"
              checked={preferencia === o.id}
              onChange={() => elegirTema(o.id)}
            />
            {o.nombre}
          </label>
        ))}
      </div>
    </Seccion>
  );
}
