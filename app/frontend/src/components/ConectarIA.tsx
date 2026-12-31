import { useEffect, useState } from 'react';
import { useStore } from '../store/useStore';
import { api, mensajeDeError, type EstadoMcp } from '../lib/api';
import { Seccion } from './Seccion';

// "Conectar una IA" (#315): enciende el servidor MCP de este equipo y da lo que se pega en la IA.
// La clave no se muestra: solo se copia.
export function SeccionConectarIA() {
  const showToast = useStore((s) => s.showToast);
  const [estado, setEstado] = useState<EstadoMcp | null>(null);
  const [ocupado, setOcupado] = useState(false);

  useEffect(() => {
    void api.estadoMcp().then(setEstado).catch((e) => showToast(mensajeDeError(e), 'danger'));
  }, [showToast]);

  const correr = async (accion: () => Promise<EstadoMcp>, aviso: string) => {
    setOcupado(true);
    try {
      setEstado(await accion());
      showToast(aviso);
    } catch (e) {
      showToast(mensajeDeError(e), 'danger');
    } finally {
      setOcupado(false);
    }
  };

  const copiar = async (texto: string, aviso: string) => {
    try {
      await navigator.clipboard.writeText(texto);
      showToast(aviso);
    } catch {
      showToast('No se pudo copiar', 'danger');
    }
  };

  const activo = !!estado?.activo;
  const { url = '', clave = '' } = estado ?? {};
  const comando = `claude mcp add --scope user --transport http branchboard ${url} --header "Authorization: Bearer ${clave}"`;
  const json = JSON.stringify(
    { mcpServers: { branchboard: { type: 'http', url, headers: { Authorization: `Bearer ${clave}` } } } },
    null,
    2
  );

  return (
    <Seccion title="Conectar una IA">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 text-sm">
          <span className="text-muted">Servidor MCP</span>
          <span className={`chip ml-3 border ${activo ? 'border-primary/40 bg-primary/15 text-primary' : 'border-border text-faint'}`}>
            {activo ? 'Encendido' : 'Apagado'}
          </span>
          {activo && <div className="mt-1 truncate font-mono text-xs text-faint">{url}</div>}
        </div>
        <button
          className={activo ? 'btn-outline btn-sm' : 'btn-primary btn-sm'}
          disabled={ocupado || !estado}
          onClick={() => void correr(() => api.activarMcp(!activo), activo ? 'Servidor MCP apagado' : 'Servidor MCP encendido')}
        >
          {activo ? 'Apagar' : 'Encender'}
        </button>
      </div>
      {activo && (
        <>
        <label className="mt-4 flex w-fit cursor-pointer items-center gap-2 text-sm text-text">
          <input
            type="checkbox"
            checked={estado.solo_lectura}
            disabled={ocupado}
            onChange={(e) => {
              const valor = e.target.checked;
              void correr(() => api.soloLecturaMcp(valor), valor ? 'La IA solo puede leer' : 'La IA puede hacer cambios');
            }}
          />
          Solo lectura
        </label>
        <div className="mt-4 flex flex-wrap gap-2">
          <button className="btn-outline btn-sm" onClick={() => void copiar(comando, 'Comando copiado: pégalo en una terminal')}>
            Copiar comando para Claude Code
          </button>
          <button className="btn-outline btn-sm" onClick={() => void copiar(json, 'Configuración copiada')}>
            Copiar configuración para otra IA
          </button>
          <button
            className="btn-ghost btn-sm"
            disabled={ocupado}
            onClick={() => void correr(api.renovarClaveMcp, 'Clave cambiada: vuelve a conectar tus IA')}
          >
            Cambiar clave
          </button>
        </div>
        </>
      )}
    </Seccion>
  );
}
