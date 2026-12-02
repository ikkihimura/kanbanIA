import { useEffect, useId, useRef, useState } from "react";
import type { ApiKeyStatus } from "../../contracts/generated/ApiKeyStatus";
import {
  deleteAnthropicApiKey,
  getApiKeyStatus,
  setAnthropicApiKey,
  type UiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";

/** Mensaje propio para el llavero: el del núcleo es genérico y aquí se dice qué hacer. */
export const SECRET_STORE_MESSAGE =
  "No se pudo acceder al llavero del sistema. Puede estar bloqueado o no disponible, o se denegó el acceso: vuelve a intentarlo.";

/** El llavero agotó el tiempo (`secret_store_timeout`): no se sabe si se aplicó el cambio. */
export const SECRET_STORE_TIMEOUT_MESSAGE =
  "El llavero del sistema no respondió a tiempo: no se sabe si se aplicó el cambio. Mira arriba el estado de la clave antes de repetirlo.";

/** Texto propio de la UI: el del núcleo o el del transporte nunca se muestra al guardar. */
export const INVALID_KEY_MESSAGE =
  "La clave no es válida: debe empezar por sk-ant- y tener solo letras, números, guiones y guiones bajos, sin espacios. Cópiala de nuevo de la consola de Anthropic.";

export const EMPTY_KEY_MESSAGE = "Pega la clave de API de Anthropic.";

export const GENERIC_SAVE_ERROR =
  "No se pudo guardar la clave. Comprueba arriba si quedó guardada y vuelve a intentarlo.";

/**
 * Error al guardar, solo a partir del `code`. El mensaje del error nunca se lee: un fallo de
 * deserialización del transporte podría repetir la clave (`invalid type: string "sk-ant-…"`).
 */
function saveError(caught: unknown): UiError {
  const code =
    typeof caught === "object" && caught !== null && "code" in caught
      ? caught.code
      : undefined;
  if (code === "secret_store_unavailable")
    return { code, message: SECRET_STORE_MESSAGE };
  if (code === "secret_store_timeout")
    return { code, message: SECRET_STORE_TIMEOUT_MESSAGE };
  if (code === "validation")
    return { code, field: "key", message: INVALID_KEY_MESSAGE };
  return { message: GENERIC_SAVE_ERROR };
}

/** Borrar no recibe la clave: su mensaje se puede mostrar, salvo el del llavero. */
function deleteError(error: UiError): UiError {
  if (error.code === "secret_store_unavailable")
    return { ...error, message: SECRET_STORE_MESSAGE };
  if (error.code === "secret_store_timeout")
    return { ...error, message: SECRET_STORE_TIMEOUT_MESSAGE };
  return error;
}

/**
 * Clave de API de Anthropic del perfil (HU-039), para «Claude Code con clave de API». Se guarda
 * en el llavero del sistema y nunca se vuelve a mostrar: la UI solo sabe si hay una. El campo
 * no es controlado: la clave no pasa por el estado de React y se borra del campo al guardar.
 */
export function ApiKeyPanel() {
  const id = useId();
  const status = useIpcResource(getApiKeyStatus);
  // Guardar no usa `useMutation`: su estado conservaría el error crudo (ver `saveError`).
  const [saving, setSaving] = useState(false);
  const remove = useMutation(deleteAnthropicApiKey);
  const inputRef = useRef<HTMLInputElement>(null);
  // Solo si hay algo escrito (para avisar al cerrar con la clave sin guardar), nunca la clave.
  const [hasText, setHasText] = useState(false);
  const [saveFailure, setSaveFailure] = useState<UiError | null>(null);
  const [removeError, setRemoveError] = useState<UiError | null>(null);
  const [message, setMessage] = useState("");
  const [confirming, setConfirming] = useState(false);
  useUnsavedChangesGuard(hasText);

  const triggerRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const statusRef = useRef<HTMLParagraphElement>(null);
  // Al cerrar la confirmación: con la clave aún guardada, el foco vuelve al disparador; tras
  // borrarla (el disparador ya no existe), al estado.
  const afterConfirm = useRef<"trigger" | "status" | null>(null);
  useEffect(() => {
    if (confirming) {
      cancelRef.current?.focus();
      return;
    }
    const target = afterConfirm.current;
    afterConfirm.current = null;
    if (target === "trigger") triggerRef.current?.focus();
    else if (target === "status") statusRef.current?.focus();
  }, [confirming]);

  const configured =
    status.state.status === "ready" ? status.state.data.configured : null;
  const busy = saving || remove.pending;

  /** El núcleo devuelve el estado nuevo: se muestra sin otra lectura. */
  function show(next: ApiKeyStatus) {
    status.run(() => Promise.resolve(next), { keepData: true });
  }

  /** Tras un error no se sabe si el llavero cambió (p. ej. tiempo agotado): se vuelve a leer. */
  function recheck() {
    status.run(getApiKeyStatus, { keepData: true });
  }

  async function handleSave() {
    const input = inputRef.current;
    if (!input || saving) return;
    setMessage("");
    if (input.value.trim() === "") {
      setSaveFailure({
        code: "validation",
        field: "key",
        message: EMPTY_KEY_MESSAGE,
      });
      return;
    }
    const replacing = configured === true;
    setSaving(true);
    setSaveFailure(null);
    try {
      const next = await setAnthropicApiKey(input.value);
      input.value = "";
      setHasText(false);
      show(next);
      setMessage(replacing ? "Clave sustituida." : "Clave guardada.");
    } catch (caught: unknown) {
      setSaveFailure(saveError(caught));
      recheck();
    } finally {
      setSaving(false);
    }
  }

  async function handleDelete() {
    setMessage("");
    const result = await remove.mutate(undefined);
    if (result.ok) {
      setRemoveError(null);
      show(result.value);
      setMessage("Clave borrada.");
      afterConfirm.current = "status";
      setConfirming(false);
    } else {
      setRemoveError(deleteError(result.error));
      recheck();
    }
  }

  function closeConfirm() {
    afterConfirm.current = "trigger";
    setRemoveError(null);
    setConfirming(false);
  }

  const keyError = saveFailure?.field === "key" ? saveFailure : null;
  const generalError = saveFailure && !keyError ? saveFailure : null;
  const describedBy = [`${id}-hint`, keyError ? `${id}-key-error` : null]
    .filter(Boolean)
    .join(" ");

  return (
    <section className="field" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="run-start__label">
        Clave de API de Anthropic
      </h3>
      <p className="field__hint">
        Para «Claude Code con clave de API». Los intentos con clave de API se
        cobran en tu cuenta de Anthropic, no en tu suscripción. Exigen un tope
        de gasto.
      </p>

      <p ref={statusRef} tabIndex={-1}>
        <span className="run-start__label">Estado: </span>
        {status.state.status === "loading" &&
          "Comprobando el llavero del sistema…"}
        {status.state.status === "error" &&
          `No se pudo comprobar el llavero del sistema (${status.state.message}).`}
        {configured === true && "Guardada en el llavero del sistema"}
        {configured === false && "No hay ninguna clave guardada"}
      </p>
      {status.state.status === "error" && (
        <button
          type="button"
          className="button button--secondary"
          onClick={() => {
            status.run(getApiKeyStatus);
          }}
        >
          Volver a comprobar
        </button>
      )}

      <form
        className="team-form"
        aria-label="Clave de API de Anthropic"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          void handleSave();
        }}
      >
        <div className="field">
          <label htmlFor={`${id}-key`}>
            {configured === true ? "Nueva clave de API" : "Clave de API"}
          </label>
          <input
            id={`${id}-key`}
            ref={inputRef}
            type="password"
            name="anthropic-api-key"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            aria-invalid={keyError ? true : undefined}
            aria-describedby={describedBy}
            onChange={(event) => {
              setHasText(event.target.value !== "");
              setSaveFailure(null);
              setMessage("");
            }}
          />
          <span id={`${id}-hint`} className="field__hint">
            Empieza por sk-ant- (solo letras, números, guiones y guiones bajos).
            Se guarda en el llavero del sistema y no se vuelve a mostrar.
          </span>
          <FieldError id={`${id}-key-error`} error={keyError} />
        </div>

        {generalError && (
          <p className="panel__error" role="alert">
            {generalError.message}
          </p>
        )}

        <div className="run-start__actions">
          <button
            type="submit"
            className="button"
            aria-busy={saving}
            disabled={busy || confirming}
          >
            {configured === true ? "Sustituir clave" : "Guardar clave"}
          </button>
          {configured === true && !confirming && (
            <button
              type="button"
              className="button button--danger"
              ref={triggerRef}
              disabled={busy}
              onClick={() => {
                setMessage("");
                setConfirming(true);
              }}
            >
              Borrar clave…
            </button>
          )}
          <p role="status" className="relations__saved">
            {message && `✓ ${message}`}
          </p>
        </div>
      </form>

      {confirming && (
        <div
          className="repo__confirm retention__confirm"
          role="alertdialog"
          aria-labelledby={`${id}-confirm-title`}
          aria-describedby={`${id}-confirm-body`}
          onKeyDown={(event) => {
            if (event.key === "Escape" && !remove.pending) {
              event.stopPropagation();
              closeConfirm();
            }
          }}
        >
          <p id={`${id}-confirm-title`}>
            <strong>¿Borrar la clave de API del llavero del sistema?</strong>
          </p>
          <p id={`${id}-confirm-body`}>
            No se puede recuperar: para volver a usar «Claude Code con clave de
            API» tendrás que pegarla de nuevo. Los intentos que ya se lanzaron
            conservan la clave que recibieron.
          </p>
          {removeError && (
            <p className="panel__error" role="alert">
              {removeError.code === "secret_store_unavailable" ||
              removeError.code === "secret_store_timeout"
                ? removeError.message
                : `No se pudo borrar la clave: ${removeError.message}`}
            </p>
          )}
          <div className="repo__actions">
            <button
              type="button"
              className="button button--danger"
              aria-busy={remove.pending}
              disabled={remove.pending}
              onClick={() => {
                void handleDelete();
              }}
            >
              Borrar
            </button>
            <button
              type="button"
              className="button button--secondary"
              ref={cancelRef}
              disabled={remove.pending}
              onClick={closeConfirm}
            >
              Cancelar
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
