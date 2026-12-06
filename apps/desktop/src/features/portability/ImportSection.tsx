import { useId, useState } from "react";
import type { ImportPreview } from "../../contracts/generated/ImportPreview";
import { applyImport, previewImport } from "../../shared/ipc/commands";
import { useMutation } from "../../shared/ipc/useMutation";
import { chooseFolder } from "../../shared/ui/chooseFolder";
import {
  allResolved,
  conflictsOf,
  ImportPreviewChoices,
  resolutionsFor,
  summarizeActions,
  type Choices,
} from "./ImportPreviewChoices";

interface Props {
  /** Importación aplicada: abrir el proyecto con un aviso del resultado. */
  onImported: (projectId: string, notice: string) => void;
}

/**
 * Importar un paquete Markdown en dos pasos: vista previa con validación y, después,
 * aplicar en una transacción. Los conflictos se resuelven uno a uno antes de aplicar.
 */
export function ImportSection({ onImported }: Props) {
  const id = useId();
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [choices, setChoices] = useState<Choices>({});
  const previewer = useMutation(previewImport);
  const applier = useMutation(applyImport);

  async function load(folder: string) {
    setPreview(null);
    setChoices({});
    applier.reset();
    const result = await previewer.mutate(folder);
    if (result.ok) setPreview(result.value);
  }

  async function choose() {
    const folder = await chooseFolder(
      "Elige la carpeta del paquete a importar",
    );
    if (folder === null) return;
    setPath(folder);
    await load(folder);
  }

  function cancel() {
    setPath(null);
    setPreview(null);
    setChoices({});
    previewer.reset();
    applier.reset();
  }

  const conflicts = conflictsOf(preview);
  const resolved = allResolved(conflicts, choices);

  async function handleApply() {
    if (!preview || path === null) return;
    const result = await applier.mutate({
      path,
      fingerprint: preview.fingerprint,
      resolutions: resolutionsFor(conflicts, choices),
    });
    if (result.ok) {
      const r = result.value;
      onImported(
        r.projectId,
        `Importación aplicada: ${String(r.created)} creadas, ${String(r.updated)} actualizadas, ${String(r.unchanged)} sin cambios, ${String(r.keptLocal)} conservadas.`,
      );
    }
  }

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`} className="panel__title">
        Importar paquete
      </h2>
      <p className="field__hint">
        Elige una carpeta exportada. Primero verás qué cambiará; nada se guarda
        hasta que pulses «Aplicar importación». Nunca se borran datos locales ni
        se importan aceptaciones.
      </p>
      <div className="repo__actions">
        <button
          type="button"
          className="button button--secondary"
          aria-busy={previewer.pending}
          disabled={previewer.pending || applier.pending}
          onClick={() => {
            void choose();
          }}
        >
          Elegir paquete…
        </button>
        {path !== null && (
          <button
            type="button"
            className="button button--secondary"
            disabled={applier.pending}
            onClick={cancel}
          >
            Cancelar
          </button>
        )}
      </div>
      {previewer.pending && (
        <p className="panel__muted" role="status">
          Leyendo y validando el paquete…
        </p>
      )}
      {previewer.error && (
        <p className="field__error" role="alert">
          No se puede importar: {previewer.error.message}
        </p>
      )}

      {preview && (
        <div className="import-preview">
          <h3 className="relations__title">
            {preview.projectExists
              ? `Actualizar «${preview.projectName}»`
              : `Crear el proyecto «${preview.projectName}»`}
          </h3>
          <p role="status">
            Vista previa lista. {summarizeActions(preview.items)}
          </p>
          <ImportPreviewChoices
            preview={preview}
            choices={choices}
            onChoose={(itemId, choice) => {
              setChoices({ ...choices, [itemId]: choice });
              applier.reset();
            }}
          />

          {applier.error && (
            <div role="alert">
              <p className="field__error">{applier.error.message}</p>
              {applier.error.code === "validation" && path !== null && (
                <button
                  type="button"
                  className="button button--secondary"
                  onClick={() => {
                    void load(path);
                  }}
                >
                  Volver a previsualizar
                </button>
              )}
            </div>
          )}
          <button
            type="button"
            className="button"
            aria-busy={applier.pending}
            aria-describedby={resolved ? undefined : `${id}-pending`}
            disabled={!resolved || applier.pending}
            onClick={() => {
              void handleApply();
            }}
          >
            Aplicar importación
          </button>
          {!resolved && (
            <p id={`${id}-pending`} className="field__hint">
              Elige una opción en cada conflicto para poder aplicar.
            </p>
          )}
        </div>
      )}
    </section>
  );
}
