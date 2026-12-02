import { useCallback, useEffect, useRef, useState } from "react";
import type { BuildingFloor } from "../../contracts/generated/BuildingFloor";
import {
  describeError,
  getBuilding,
  onAgentChange,
  onRunActivity,
  onRunChange,
} from "../../shared/ipc/commands";

/** Respaldo de los avisos: solo mientras hay intentos en marcha y la ventana se ve. */
export const BUILDING_POLL_MS = 15_000;

/**
 * Ventana única para agrupar los avisos (`run-change`, `agent-change`, `run-activity`): el
 * primero la abre y al cerrarla se relee una vez, lleguen los que lleguen por cualquier canal.
 */
export const BUILDING_BATCH_MS = 500;

export interface BuildingOverviewState {
  /** Última lectura buena; `null` hasta la primera. Un error posterior no la borra. */
  floors: BuildingFloor[] | null;
  /** Error de la última lectura; `null` si fue bien. */
  error: string | null;
  /** Relectura pedida por la persona: sin esperar la ventana de agrupación. */
  refresh: () => void;
}

/**
 * Lectura viva de `getBuilding` (HU-034), compartida por el edificio y por los indicadores del
 * tablero (HU-035). Lee al montarse y relee con los avisos del host y un intervalo de respaldo.
 */
export function useBuildingOverview(): BuildingOverviewState {
  // Última lectura buena del edificio; un error posterior no la borra.
  const [floors, setFloors] = useState<BuildingFloor[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Planificador único de relecturas. Los tres avisos y el intervalo pasan por aquí:
  // - una sola ventana de agrupación (`BUILDING_BATCH_MS`);
  // - nunca más de una lectura en vuelo: si llega algo con una en curso, queda pendiente y se
  //   relee una vez al terminar (ninguna respuesta se descarta);
  // - con la ventana oculta no se lee: queda pendiente y se relee una vez al volver.
  const scheduler = useRef({
    alive: false,
    inFlight: false,
    pending: false,
    timer: undefined as ReturnType<typeof setTimeout> | undefined,
  });
  const readNow = useCallback(() => {
    const state = scheduler.current;
    if (!state.alive) return;
    if (state.inFlight) {
      state.pending = true;
      return;
    }
    read();

    function read(): void {
      state.inFlight = true;
      state.pending = false;
      getBuilding().then(
        (data) => {
          if (state.alive) {
            setFloors(data.floors);
            setError(null);
          }
          done();
        },
        (failure: unknown) => {
          if (state.alive) setError(describeError(failure));
          done();
        },
      );
    }
    function done(): void {
      state.inFlight = false;
      // Lo que llegó durante la lectura se atiende ahora, una sola vez. Con la ventana
      // oculta sigue pendiente hasta `visibilitychange`.
      if (
        state.alive &&
        state.pending &&
        document.visibilityState === "visible"
      )
        read();
    }
  }, []);
  /** Relectura por un aviso o por el intervalo: agrupada y solo con la ventana visible. */
  const requestRead = useCallback(() => {
    const state = scheduler.current;
    if (!state.alive || state.timer !== undefined) return;
    state.timer = setTimeout(() => {
      state.timer = undefined;
      if (document.visibilityState !== "visible") state.pending = true;
      else readNow();
    }, BUILDING_BATCH_MS);
  }, [readNow]);
  /** Relectura pedida por la persona («Actualizar», «Reintentar»): sin esperar la ventana. */
  const refresh = useCallback(() => {
    const state = scheduler.current;
    if (state.timer !== undefined) {
      clearTimeout(state.timer);
      state.timer = undefined;
    }
    readNow();
  }, [readNow]);

  useEffect(() => {
    const state = scheduler.current;
    state.alive = true;
    readNow();

    const stops: (() => void)[] = [];
    const listen = (subscription: Promise<() => void>) => {
      void subscription.then(
        (stop) => {
          if (state.alive) stops.push(stop);
          else stop();
        },
        () => {
          // Sin eventos la app sigue funcionando: quedan el intervalo y «Actualizar».
        },
      );
    };
    // Los avisos no llevan datos útiles aquí: de cualquier proyecto o intento, solo piden releer.
    listen(onRunChange(requestRead));
    listen(onAgentChange(requestRead));
    listen(onRunActivity(requestRead));

    const onVisibility = () => {
      if (document.visibilityState === "visible" && state.pending) readNow();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      state.alive = false;
      if (state.timer !== undefined) clearTimeout(state.timer);
      state.timer = undefined;
      state.inFlight = false;
      state.pending = false;
      document.removeEventListener("visibilitychange", onVisibility);
      for (const stop of stops) stop();
    };
  }, [readNow, requestRead]);

  // Respaldo de los avisos, solo mientras hay intentos en marcha.
  const running = floors?.some((f) => f.runs.length > 0) ?? false;
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(requestRead, BUILDING_POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [running, requestRead]);

  return { floors, error, refresh };
}
