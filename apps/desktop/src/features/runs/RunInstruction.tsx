// HU-048: indicaciones de la persona al coordinador de un intento y fin de la sesión.
import { useEffect, useId, useRef, useState } from "react";
import type { RunInstruction } from "../../contracts/generated/RunInstruction";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import {
  endRunSession,
  getRunSettings,
  newRequestId,
  sendRunInstruction,
  type UiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { formatDateTime } from "../../shared/ui/format";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import {
  acceptsInstruction,
  isCancelPending,
  isSessionEnding,
} from "./runFormat";

/** Igual que el límite del núcleo; el núcleo vuelve a validarlo. */
export const MAX_INSTRUCTION_CHARS = 4000;

/** Caracteres como los cuenta el núcleo (puntos de código, no unidades UTF-16). */
function countChars(text: string): number {
  return Array.from(text).length;
}

/** «4 000»: miles con espacio de no separación (`Intl` en español no agrupa cuatro cifras). */
function formatCount(value: number): string {
  return String(value).replace(/\B(?=(\d{3})+$)/g, "\u00a0");
}

interface FormProps {
  projectId: string;
  run: RunSummary;
  /**
   * Indicación ya enviada que el agente aún no ha recibido, si se conoce: el núcleo solo
   * admite una pendiente a la vez.
   */
  pending: RunInstruction | null;
  /** Algo cambió en el intento (o el núcleo dice que ya no admite indicaciones): reléelo. */
  onChanged: () => void;
}

/**
 * Cuadro «Indicación para el coordinador» de la Mesa. Solo se puede escribir con la sesión
 * esperando (`waiting_instruction`); mientras el agente trabaja el cuadro sigue a la vista,
 * sin admitir texto, para que se sepa que existe.
 *
 * El cuadro bloqueado es de solo lectura con `aria-disabled` (no `disabled`): así conserva el
 * foco tras enviar y se puede seguir escribiendo en cuanto termine el turno.
 */
export function InstructionForm({
  projectId,
  run,
  pending,
  onChanged,
}: FormProps) {
  const id = useId();
  const [text, setText] = useState("");
  const [localError, setLocalError] = useState<UiError | null>(null);
  const [sent, setSent] = useState<number | null>(null);
  const send = useMutation(sendRunInstruction);
  // El mismo envío (mismo texto) conserva su `requestId` al reintentar; otro texto estrena uno.
  const attempt = useRef<{ text: string; requestId: string } | null>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const settings = useIpcResource(getRunSettings);
  useUnsavedChangesGuard(text.trim() !== "");

  const working = run.state === "running" || run.state === "waiting_approval";
  const ending = isSessionEnding(run);
  const cancelling = isCancelPending(run);
  const open = acceptsInstruction(run);
  const writable = open && pending === null && !send.pending;
  const chars = countChars(text);

  const blocked = cancelling
    ? "Se está cancelando el intento: ya no admite indicaciones."
    : ending
      ? "Terminando la sesión…"
      : working
        ? "Podrás escribirle cuando termine su turno."
        : pending !== null
          ? `La indicación #${String(pending.number)} está enviada: el agente aún no la ha recibido.`
          : null;

  const serverError = send.error;
  const textError =
    localError ?? (serverError?.field === "text" ? serverError : null);
  const generalError =
    serverError !== null && serverError.field !== "text" ? serverError : null;

  async function submit() {
    if (!writable) return;
    const trimmed = text.trim();
    setSent(null);
    if (trimmed === "") {
      setLocalError({
        code: "validation",
        field: "text",
        message: "Escribe la indicación antes de enviarla.",
      });
      return;
    }
    if (countChars(trimmed) > MAX_INSTRUCTION_CHARS) {
      setLocalError({
        code: "validation",
        field: "text",
        message: `La indicación admite como máximo ${formatCount(MAX_INSTRUCTION_CHARS)} caracteres.`,
      });
      return;
    }
    setLocalError(null);
    if (attempt.current?.text !== trimmed)
      attempt.current = { text: trimmed, requestId: newRequestId() };
    const result = await send.mutate({
      requestId: attempt.current.requestId,
      projectId,
      runId: run.id,
      text: trimmed,
    });
    if (result.ok) {
      attempt.current = null;
      setText("");
      setSent(result.value.number);
      box.current?.focus();
      onChanged();
    } else if (result.error.code === "instruction_closed") {
      // El intento ya no espera: el borrador se conserva y se relee su estado.
      onChanged();
    }
  }

  const idle =
    settings.state.status === "ready"
      ? `La sesión se cierra sola tras ${String(settings.state.data.idleMinutes)} ${settings.state.data.idleMinutes === 1 ? "minuto" : "minutos"} sin indicaciones.`
      : "La sesión se cierra sola tras un tiempo sin indicaciones.";

  return (
    <section className="instruction" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="mesa__run">
        Indicaciones
      </h3>
      <form
        className="instruction__form"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <div className="field">
          <label htmlFor={`${id}-text`}>Indicación para el coordinador</label>
          <textarea
            id={`${id}-text`}
            ref={box}
            rows={4}
            value={text}
            readOnly={!writable}
            aria-disabled={writable ? undefined : true}
            aria-invalid={textError ? true : undefined}
            aria-describedby={[
              blocked !== null ? `${id}-blocked` : null,
              `${id}-hint`,
              `${id}-count`,
              textError ? `${id}-error` : null,
            ]
              .filter(Boolean)
              .join(" ")}
            aria-keyshortcuts="Meta+Enter Control+Enter"
            onChange={(event) => {
              if (!writable) return;
              setText(event.target.value);
              setLocalError(null);
              setSent(null);
              send.reset();
            }}
            onKeyDown={(event) => {
              // Intro añade una línea; ⌘ o Ctrl + Intro envía.
              if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey))
                return;
              event.preventDefault();
              void submit();
            }}
          />
          {blocked !== null && (
            <p id={`${id}-blocked`} className="instruction__blocked">
              {blocked}
            </p>
          )}
          <span id={`${id}-hint`} className="field__hint">
            {idle} Terminar la sesión no acepta la historia. Intro añade una
            línea; ⌘ o Ctrl + Intro envía.
          </span>
          <span
            id={`${id}-count`}
            className={`instruction__count${chars > MAX_INSTRUCTION_CHARS ? " instruction__count--over" : ""}`}
          >
            {formatCount(chars)} de {formatCount(MAX_INSTRUCTION_CHARS)}{" "}
            caracteres
            {chars > MAX_INSTRUCTION_CHARS && " (sobran)"}
          </span>
          <FieldError id={`${id}-error`} error={textError} />
        </div>
        {generalError !== null && (
          <p className="run-form__alert" role="alert">
            No se envió la indicación: {generalError.message}
          </p>
        )}
        <div className="instruction__actions">
          <button
            type="submit"
            className="button"
            disabled={!writable}
            aria-busy={send.pending || undefined}
          >
            {send.pending ? "Enviando…" : "Enviar"}
          </button>
          <p className="instruction__status" role="status">
            {sent !== null && `Indicación enviada (#${String(sent)}).`}
          </p>
        </div>
      </form>
      <EndSessionControl
        projectId={projectId}
        run={run}
        onChanged={onChanged}
      />
    </section>
  );
}

interface EndProps {
  projectId: string;
  run: RunSummary;
  onChanged: () => void;
}

/**
 * «Terminar sesión» con confirmación en línea (sin diálogo). Solo se puede con la sesión
 * esperando una indicación; el intento pasa a «Completado» y la historia no se acepta.
 */
export function EndSessionControl({ projectId, run, onChanged }: EndProps) {
  const [confirming, setConfirming] = useState(false);
  const end = useMutation(endRunSession);
  const requestId = useRef(newRequestId());
  const trigger = useRef<HTMLButtonElement>(null);
  const keep = useRef<HTMLButtonElement>(null);
  const status = useRef<HTMLParagraphElement>(null);
  // Adónde va el foco tras el siguiente pintado (los botones cambian con la confirmación).
  const focusNext = useRef<"trigger" | "keep" | "status" | null>(null);
  const setFocus = (target: "trigger" | "keep" | "status") => {
    focusNext.current = target;
  };
  useEffect(() => {
    const target = focusNext.current;
    if (target === null) return;
    focusNext.current = null;
    ({ trigger, keep, status })[target].current?.focus();
  });

  const available = acceptsInstruction(run);
  const ending = isSessionEnding(run);
  // La sesión dejó de esperar (otro turno, cierre por inactividad…): no queda nada que confirmar.
  if (confirming && !available && !end.pending) setConfirming(false);

  const cancel = () => {
    setConfirming(false);
    end.reset();
    setFocus("trigger");
  };

  async function confirm() {
    const result = await end.mutate({
      requestId: requestId.current,
      projectId,
      runId: run.id,
    });
    if (result.ok) {
      requestId.current = newRequestId();
      setConfirming(false);
      setFocus("status");
      onChanged();
    } else if (result.error.code === "instruction_closed") {
      // Ya no espera una indicación: se muestra el motivo y se relee el intento.
      onChanged();
    }
  }

  return (
    <div className="instruction__end">
      {confirming ? (
        <div
          className="instruction__confirm"
          role="group"
          aria-label="Terminar sesión"
        >
          <p>
            ¿Terminar la sesión del intento #{run.number}? El agente se cierra y
            el intento queda «Completado». No acepta la historia.
          </p>
          <div className="instruction__actions">
            <button
              type="button"
              className="button button--danger"
              disabled={end.pending}
              aria-busy={end.pending || undefined}
              onClick={() => {
                void confirm();
              }}
            >
              {end.pending ? "Terminando…" : "Sí, terminar sesión"}
            </button>
            <button
              ref={keep}
              type="button"
              className="button button--secondary"
              disabled={end.pending}
              onClick={cancel}
            >
              No, seguir
            </button>
          </div>
        </div>
      ) : (
        <button
          ref={trigger}
          type="button"
          className="button button--secondary"
          disabled={!available}
          onClick={() => {
            end.reset();
            setConfirming(true);
            setFocus("keep");
          }}
        >
          Terminar sesión
        </button>
      )}
      {end.error !== null && (
        <p className="run-form__alert" role="alert">
          No se terminó la sesión: {end.error.message}
        </p>
      )}
      <p
        ref={status}
        tabIndex={-1}
        className="instruction__status"
        role="status"
      >
        {ending && "Terminando la sesión…"}
      </p>
    </div>
  );
}

/** Indicaciones enviadas en un intento, para su detalle: texto plano de la persona. */
export function InstructionList({
  instructions,
  ended,
}: {
  instructions: readonly RunInstruction[];
  /** El intento terminó: una indicación sin entregar ya no se entregará. */
  ended: boolean;
}) {
  const id = useId();
  if (instructions.length === 0) return null;
  return (
    <section className="instructions" aria-labelledby={`${id}-title`}>
      <h4 id={`${id}-title`} className="relations__title">
        Indicaciones
      </h4>
      <p className="field__hint">
        Lo que le escribiste al coordinador durante la sesión.
      </p>
      <ol role="list" className="instructions__list">
        {instructions.map((instruction) => (
          <li key={instruction.id} className="instructions__item">
            <p className="instructions__meta">
              <strong>Indicación #{instruction.number}</strong> ·{" "}
              <time dateTime={instruction.createdAt}>
                {formatDateTime(instruction.createdAt)}
              </time>{" "}
              <span
                className={
                  instruction.deliveredAt !== null ? "badge badge--ok" : "badge"
                }
              >
                {instruction.deliveredAt !== null
                  ? "Entregada"
                  : ended
                    ? "Sin entregar"
                    : "Pendiente"}
              </span>
            </p>
            <p className="instructions__text">{instruction.text}</p>
          </li>
        ))}
      </ol>
    </section>
  );
}
