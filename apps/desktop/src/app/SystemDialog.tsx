import { useEffect, useRef, type KeyboardEvent, type ReactNode } from "react";
import { Tabs, type TabItem } from "../shared/ui/Tabs";

export type SystemTab = "storage" | "backups" | "runs" | "retention" | "about";

interface Props {
  open: boolean;
  onClose: () => void;
  tab: SystemTab;
  onTabChange: (tab: SystemTab) => void;
  panels: Record<SystemTab, ReactNode>;
  /** Restauración en curso: solo «Copias de seguridad» sigue activo y no se puede cerrar. */
  restoring: boolean;
  /** Aviso de la app (p. ej. datos restaurados): con el diálogo abierto se muestra aquí. */
  notice: string;
}

const LABELS: { key: SystemTab; label: string }[] = [
  { key: "storage", label: "Almacenamiento" },
  { key: "backups", label: "Copias de seguridad" },
  { key: "runs", label: "Ejecuciones" },
  { key: "retention", label: "Limpieza de ejecuciones" },
  { key: "about", label: "Versión" },
];

/**
 * Ajustes del sistema en un diálogo modal con pestañas. Sigue montado aunque esté cerrado
 * (`hidden`): los paneles conservan sus borradores y la protección de cambios sin guardar de
 * «Ejecuciones» sigue activa. El resto de la app se vuelve inerte mientras está abierto (lo hace
 * `App`), así que el foco no puede salir del diálogo.
 */
export function SystemDialog({
  open,
  onClose,
  tab,
  onTabChange,
  panels,
  restoring,
  notice,
}: Props) {
  const dialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    // Al abrir, el foco va a la pestaña activa (una sola parada de tabulación en la lista).
    dialogRef.current
      ?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
      ?.focus();
  }, [open]);

  // Escape en todo el documento (tras restaurar, el foco puede quedar en <body>). Una
  // confirmación interior (restaurar, limpiar, cerrar la app) gestiona su propio Escape.
  useEffect(() => {
    if (!open || restoring) return;
    function onKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key !== "Escape") return;
      const inConfirm =
        event.target instanceof Element &&
        event.target.closest('[role="alertdialog"]') !== null;
      if (inConfirm) return;
      onClose();
    }
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, restoring, onClose]);

  const tabs: TabItem<SystemTab>[] = LABELS.map((t) => ({
    ...t,
    // Durante una restauración ninguna escritura de otro panel puede llegar a mitad.
    content:
      t.key === "backups" ? (
        panels[t.key]
      ) : (
        <div inert={restoring}>{panels[t.key]}</div>
      ),
  }));

  return (
    <div className="modal-backdrop" hidden={!open}>
      <div
        ref={dialogRef}
        className="modal modal--system panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="system-dialog-title"
        aria-busy={restoring}
        onKeyDown={(event) => {
          if (event.key === "Tab") keepFocusInside(event);
        }}
      >
        <header className="modal__header">
          <h2 id="system-dialog-title" className="panel__title">
            Sistema
          </h2>
          <button
            type="button"
            className="button button--secondary"
            disabled={restoring}
            onClick={onClose}
          >
            Cerrar
          </button>
        </header>
        <p role="status" className={notice ? "notice" : "visually-hidden"}>
          {notice && `✓ ${notice}`}
        </p>
        <Tabs
          label="Secciones del sistema"
          idPrefix="system"
          tabs={tabs}
          selected={tab}
          onSelect={onTabChange}
          keepMounted
          panelClassName="modal__body"
        />
      </div>
    </div>
  );
}

const FOCUSABLE = [
  "a[href]",
  "button:not(:disabled)",
  "input:not(:disabled)",
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "summary",
  '[tabindex]:not([tabindex="-1"])',
].join(", ");

/** Ciclo de tabulación dentro del diálogo, aunque el entorno no respete `inert`. */
function keepFocusInside(event: KeyboardEvent<HTMLElement>) {
  const focusable = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE),
  ).filter(
    // Fuera: pestañas no seleccionadas (tabindex -1), paneles ocultos y zonas inertes.
    (el) => el.tabIndex >= 0 && !el.closest("[hidden], [inert]"),
  );
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (!first || !last) return;
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus();
  }
}
