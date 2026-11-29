import { useEffect, useRef } from "react";

interface Props {
  /** Qué se perdería, p. ej. «la configuración del proyecto». */
  what: string;
  onStay: () => void;
  onLeave: () => void;
}

/**
 * Confirmación antes de una navegación dentro de la app que desmontaría editores con cambios
 * sin guardar. Por defecto (foco y Escape) se queda: perder un borrador exige un clic explícito.
 */
export function LeaveConfirmDialog({ what, onStay, onLeave }: Props) {
  const stayRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    stayRef.current?.focus();
  }, []);

  return (
    <div className="modal-backdrop">
      <div
        className="modal panel"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="leave-confirm-title"
        aria-describedby="leave-confirm-text"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            onStay();
            return;
          }
          // Mantener el foco dentro del diálogo mientras está abierto.
          if (event.key === "Tab") {
            const buttons = Array.from(
              event.currentTarget.querySelectorAll<HTMLButtonElement>(
                "button:not(:disabled)",
              ),
            );
            const first = buttons[0];
            const last = buttons[buttons.length - 1];
            if (event.shiftKey && document.activeElement === first) {
              event.preventDefault();
              last?.focus();
            } else if (!event.shiftKey && document.activeElement === last) {
              event.preventDefault();
              first?.focus();
            }
          }
        }}
      >
        <h2 id="leave-confirm-title" className="panel__title">
          Cambios sin guardar
        </h2>
        <p id="leave-confirm-text">
          Hay cambios sin guardar en {what}. Si sales ahora, se perderán.
        </p>
        <div className="repo__actions">
          <button
            type="button"
            className="button"
            ref={stayRef}
            onClick={onStay}
          >
            Seguir editando
          </button>
          <button
            type="button"
            className="button button--danger"
            onClick={onLeave}
          >
            Salir sin guardar
          </button>
        </div>
      </div>
    </div>
  );
}
