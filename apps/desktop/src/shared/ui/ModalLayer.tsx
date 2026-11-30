import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

interface ModalLayerApi {
  /** Contenedor donde se pintan los diálogos; `null` hasta que la app lo monta. */
  container: HTMLElement | null;
  setOpen: (owner: symbol, open: boolean) => void;
}

const ModalLayerContext = createContext<ModalLayerApi | null>(null);

/** Da a su subárbol la capa de diálogos de `useModalLayerHost`. */
export const ModalLayerProvider = ModalLayerContext.Provider;

/**
 * Capa de diálogos modales de la app. Quien la aloja (`App`) coloca `setContainer` como `ref`
 * de un contenedor situado **antes** de la confirmación de cierre de la ventana (que así se
 * pinta encima de cualquier diálogo) y vuelve inerte el resto mientras `open` sea cierto.
 */
export function useModalLayerHost() {
  const [container, setContainer] = useState<HTMLElement | null>(null);
  const [owners, setOwners] = useState<ReadonlySet<symbol>>(() => new Set());
  const api = useMemo<ModalLayerApi>(
    () => ({
      container,
      setOpen(owner, open) {
        setOwners((prev) => {
          if (prev.has(owner) === open) return prev;
          const next = new Set(prev);
          if (open) next.add(owner);
          else next.delete(owner);
          return next;
        });
      },
    }),
    [container],
  );
  return { api, setContainer, open: owners.size > 0 };
}

/**
 * Pinta un diálogo modal en la capa de la app y la avisa mientras está montado. Sin capa (un
 * componente probado suelto) cuelga del documento.
 */
export function ModalPortal({ children }: { children: ReactNode }) {
  const layer = useContext(ModalLayerContext);
  const [owner] = useState(() => Symbol("modal"));
  const setOpen = layer?.setOpen;

  useEffect(() => {
    if (!setOpen) return;
    setOpen(owner, true);
    return () => {
      setOpen(owner, false);
    };
  }, [setOpen, owner]);

  if (layer === null) return createPortal(children, document.body);
  return layer.container === null
    ? null
    : createPortal(children, layer.container);
}
