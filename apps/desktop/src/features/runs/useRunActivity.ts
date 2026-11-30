import { useEffect, useRef } from "react";
import { onRunActivity } from "../../shared/ipc/commands";

/** Ventana para agrupar avisos `run-activity`: una ráfaga del agente da una sola lectura. */
export const RUN_ACTIVITY_BATCH_MS = 300;

/**
 * Llama a `handler` cuando cambia la actividad de los participantes del intento `runId`
 * (HU-030). Los avisos se agrupan: el primero abre una ventana fija de
 * `RUN_ACTIVITY_BATCH_MS` y al cerrarla se llama una sola vez. El aviso no lleva la
 * actividad: solo sirve para volver a leer del núcleo. `handler` puede cambiar en cada
 * render: se usa siempre el último.
 */
export function useRunActivity(runId: string, handler: () => void): void {
  const latest = useRef(handler);
  useEffect(() => {
    latest.current = handler;
  }, [handler]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;

    void onRunActivity((change) => {
      if (!active || change.runId !== runId) return;
      timer ??= setTimeout(() => {
        timer = undefined;
        if (active) latest.current();
      }, RUN_ACTIVITY_BATCH_MS);
    }).then(
      (stop) => {
        if (active) unlisten = stop;
        else stop();
      },
      () => {
        // Sin eventos la app sigue funcionando: la lista se relee por intervalo y a mano.
      },
    );
    return () => {
      active = false;
      if (timer !== undefined) clearTimeout(timer);
      unlisten?.();
    };
  }, [runId]);
}
