import type { ReactNode } from "react";

export interface TabItem<K extends string> {
  key: K;
  label: string;
  content: ReactNode;
}

interface Props<K extends string> {
  /** Nombre accesible de la lista de pestañas. */
  label: string;
  /** Prefijo único de los id de pestañas y paneles (puede haber varias listas a la vez). */
  idPrefix: string;
  tabs: readonly TabItem<K>[];
  selected: K;
  onSelect: (key: K) => void;
  /**
   * Mantener montados los paneles ocultos: conservan borradores y estado al cambiar de pestaña
   * (y su protección de cambios sin guardar). Sin esta opción solo existe el panel visible.
   */
  keepMounted?: boolean;
  panelClassName?: string;
}

/**
 * Pestañas con el patrón WAI-ARIA de activación automática: una sola parada de tabulación,
 * flechas izquierda/derecha (circulares), Inicio y Fin.
 */
export function Tabs<K extends string>({
  label,
  idPrefix,
  tabs,
  selected,
  onSelect,
  keepMounted = false,
  panelClassName,
}: Props<K>) {
  const tabId = (key: K) => `${idPrefix}-tab-${key}`;
  const panelId = (key: K) => `${idPrefix}-panel-${key}`;
  const shown = keepMounted ? tabs : tabs.filter((t) => t.key === selected);

  return (
    <>
      <div role="tablist" aria-label={label} className="tabs">
        {tabs.map((t, index) => {
          const active = t.key === selected;
          const rendered = keepMounted || active;
          return (
            <button
              key={t.key}
              type="button"
              role="tab"
              id={tabId(t.key)}
              className="tabs__tab"
              aria-selected={active}
              aria-controls={rendered ? panelId(t.key) : undefined}
              tabIndex={active ? 0 : -1}
              onClick={() => {
                onSelect(t.key);
              }}
              onKeyDown={(event) => {
                const targets: Record<string, number> = {
                  ArrowLeft: (index - 1 + tabs.length) % tabs.length,
                  ArrowRight: (index + 1) % tabs.length,
                  Home: 0,
                  End: tabs.length - 1,
                };
                const to = targets[event.key];
                if (to === undefined) return;
                event.preventDefault();
                const next = tabs[to];
                if (!next) return;
                onSelect(next.key);
                document.getElementById(tabId(next.key))?.focus();
              }}
            >
              {t.label}
            </button>
          );
        })}
      </div>
      {shown.map((t) => (
        <div
          key={t.key}
          role="tabpanel"
          id={panelId(t.key)}
          aria-labelledby={tabId(t.key)}
          className={panelClassName}
          hidden={t.key !== selected}
        >
          {t.content}
        </div>
      ))}
    </>
  );
}
