import { createContext, useContext, useEffect, useMemo, useState } from "react";
import { setUnsavedChanges } from "../ipc/commands";

// El host guarda un solo indicador. Para que varios editores convivan (p. ej. el editor de
// historias y la configuración de Sistema), la UI lleva el conjunto de los que tienen
// borrador y envía al host la unión: hay cambios sin guardar si alguno los tiene.
const dirtyOwners = new Set<symbol>();

function report(): void {
  void setUnsavedChanges(dirtyOwners.size > 0);
}

interface UnsavedScopeApi {
  set: (owner: symbol, dirty: boolean) => void;
}

const UnsavedScopeContext = createContext<UnsavedScopeApi | null>(null);

/** Hace que los editores de su subárbol cuenten en el ámbito de `useUnsavedScope`. */
export const UnsavedScopeProvider = UnsavedScopeContext.Provider;

/**
 * Ámbito de borradores dentro de la app: dice si algún editor de su subárbol (envuelto en
 * `UnsavedScopeProvider` con `api`) tiene cambios sin guardar, para pedir confirmación antes
 * de una navegación que lo desmontaría. Los editores siguen contando también para el cierre
 * de la ventana.
 */
export function useUnsavedScope() {
  const [owners, setOwners] = useState<ReadonlySet<symbol>>(() => new Set());
  const api = useMemo<UnsavedScopeApi>(
    () => ({
      set(owner, dirty) {
        setOwners((prev) => {
          if (prev.has(owner) === dirty) return prev;
          const next = new Set(prev);
          if (dirty) next.add(owner);
          else next.delete(owner);
          return next;
        });
      },
    }),
    [],
  );
  return { dirty: owners.size > 0, api };
}

/**
 * Informa al host de si hay cambios sin guardar, para que cerrar la ventana o salir (⌘Q)
 * pida confirmación. Admite varios editores a la vez: limpiar uno no borra el borrador de
 * otro. Al desmontar el componente, deja de contar el suyo. Si hay un `UnsavedScopeProvider`
 * por encima, cuenta también en ese ámbito.
 */
export function useUnsavedChangesGuard(dirty: boolean) {
  const [owner] = useState(() => Symbol("unsaved-changes"));
  const scope = useContext(UnsavedScopeContext);

  useEffect(() => {
    if (dirty) dirtyOwners.add(owner);
    else dirtyOwners.delete(owner);
    report();
    scope?.set(owner, dirty);
  }, [dirty, owner, scope]);

  useEffect(
    () => () => {
      dirtyOwners.delete(owner);
      report();
      scope?.set(owner, false);
    },
    [owner, scope],
  );
}
