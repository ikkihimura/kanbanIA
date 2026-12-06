import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { ImportItem } from "../../contracts/generated/ImportItem";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import type { RepositoryPlan } from "../../contracts/generated/RepositoryPlan";
import {
  applyRepositoryPlan,
  exportRepositoryPlan,
  previewRepositoryPlan,
} from "../../shared/ipc/commands";
import { useMutation } from "../../shared/ipc/useMutation";
import { ModalPortal } from "../../shared/ui/ModalLayer";
import {
  allResolved,
  conflictsOf,
  ImportPreviewChoices,
  resolutionsFor,
  summarizeActions,
  type Choices,
} from "../portability/ImportPreviewChoices";
import { keepFocusInside } from "../runs/RunConversationDialog";

interface Props {
  projectId: string;
  repository: RepositoryLink;
  /** Lo que leyó quien abre el diálogo (al vincular); sin ella, se lee al abrir. */
  initialPlan?: RepositoryPlan;
  onClose: () => void;
}

/** Lo que cambiaría al aplicar: lo demás ya coincide o se conserva lo local. */
function applicable(items: ImportItem[]): number {
  return items.filter(
    (i) =>
      i.action === "create" || i.action === "update" || i.action === "conflict",
  ).length;
}

/** Resumen de la diferencia entre el repositorio y la app (CA-4), a petición. */
function difference(items: ImportItem[]): string {
  if (items.length === 0) {
    return "La carpeta kanbania/ no tiene historias ni épicas.";
  }
  if (items.every((i) => i.action === "unchanged")) {
    return "El repositorio y la app coinciden.";
  }
  const count = applicable(items);
  if (count === 0) {
    return "Nada que aplicar: lo de la app es más reciente. Exporta para llevarlo al repositorio.";
  }
  return count === 1
    ? "1 cambio por aplicar."
    : `${String(count)} cambios por aplicar.`;
}

/**
 * Planificación versionada en el repositorio (HU-050): importar la carpeta `kanbania/` del
 * repositorio en el proyecto vinculado, con la misma vista previa que «Importar paquete», o
 * exportar ahí la planificación de la app. Todo es explícito: nada se aplica ni se escribe sin
 * que la persona lo pulse, y la app nunca hace commit.
 */
export function RepositoryPlanDialog({
  projectId,
  repository,
  initialPlan,
  onClose,
}: Props) {
  const id = useId();
  const titleRef = useRef<HTMLHeadingElement>(null);
  const exportRef = useRef<HTMLButtonElement>(null);
  const [plan, setPlan] = useState<RepositoryPlan | null>(initialPlan ?? null);
  const [choices, setChoices] = useState<Choices>({});
  const [notice, setNotice] = useState("");
  const [stale, setStale] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const previewer = useMutation(previewRepositoryPlan);
  const applier = useMutation(applyRepositoryPlan);
  const exporter = useMutation(exportRepositoryPlan);
  const readPlan = previewer.mutate;

  const refresh = useCallback(async () => {
    const read = await readPlan({ projectId, repositoryId: repository.id });
    if (!read.ok) return;
    setPlan(read.value);
    setChoices({});
  }, [readPlan, projectId, repository.id]);

  const readOnOpen = useRef(initialPlan === undefined);
  useEffect(() => {
    titleRef.current?.focus();
    if (readOnOpen.current) {
      readOnOpen.current = false;
      void refresh();
    }
  }, [refresh]);

  useEffect(() => {
    function onKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  const preview = plan?.preview ?? null;
  const conflicts = conflictsOf(preview);
  const resolved = allResolved(conflicts, choices);
  const pendingCount = preview ? applicable(preview.items) : 0;
  const busy = previewer.pending || applier.pending || exporter.pending;

  async function handleApply() {
    if (!preview) return;
    setNotice("");
    setStale(false);
    const applied = await applier.mutate({
      projectId,
      repositoryId: repository.id,
      fingerprint: preview.fingerprint,
      resolutions: resolutionsFor(conflicts, choices),
    });
    if (applied.ok) {
      const r = applied.value;
      setNotice(
        `Planificación aplicada: ${String(r.created)} creadas, ${String(r.updated)} actualizadas, ${String(r.unchanged)} sin cambios, ${String(r.keptLocal)} conservadas.`,
      );
      await refresh();
    } else if (applied.error.field === "fingerprint") {
      // La huella ya no vale: se vuelve a leer para que la persona revise y aplique de nuevo.
      setStale(true);
      await refresh();
    }
  }

  async function handleExport() {
    setNotice("");
    setStale(false);
    applier.reset();
    const exported = await exporter.mutate({
      projectId,
      repositoryId: repository.id,
    });
    if (!exported.ok) return;
    const r = exported.value;
    setConfirming(false);
    setNotice(
      `Planificación exportada en ${r.folderName}/ (${String(r.stories)} historias, ${String(r.epics)} épicas). No se ha hecho commit: revisa el cambio en Git.`,
    );
    await refresh();
  }

  function closeConfirm() {
    setConfirming(false);
    exporter.reset();
  }

  // Al cerrar la confirmación, el foco vuelve al botón que la abrió.
  const wasConfirming = useRef(false);
  useEffect(() => {
    if (wasConfirming.current && !confirming) exportRef.current?.focus();
    wasConfirming.current = confirming;
  }, [confirming]);

  const applyError =
    applier.error && applier.error.field !== "fingerprint"
      ? applier.error.message
      : null;

  return (
    <ModalPortal>
      <div className="modal-backdrop">
        <div
          className="modal modal--wide modal--import panel"
          role="dialog"
          aria-modal="true"
          aria-labelledby={`${id}-title`}
          aria-describedby={`${id}-note`}
          onKeyDown={(event) => {
            if (event.key === "Tab") keepFocusInside(event);
          }}
        >
          <header className="modal__header">
            <h2
              id={`${id}-title`}
              className="panel__title"
              ref={titleRef}
              tabIndex={-1}
            >
              Planificación de «{repository.name}»
            </h2>
            <button
              type="button"
              className="button button--secondary"
              onClick={onClose}
            >
              Cerrar
            </button>
          </header>
          <p id={`${id}-note`} className="field__hint">
            La planificación del proyecto puede guardarse en la carpeta{" "}
            <code>kanbania/</code> del repositorio para que viaje con el código.
            No hay sincronización automática: importar y exportar ocurren solo
            cuando los pulsas. Al exportar, el cambio aparece en Git y tú
            decides el commit.
          </p>

          <div role="status" aria-live="polite" className="import__status">
            {previewer.pending && (
              <p className="panel__muted">Leyendo la carpeta kanbania/…</p>
            )}
            {notice !== "" && <p className="notice">{notice}</p>}
            {plan !== null && !plan.found && (
              <p>
                Este repositorio no tiene planificación: no hay carpeta{" "}
                <code>kanbania/</code>.
              </p>
            )}
            {preview !== null && (
              <p>
                <strong>{difference(preview.items)}</strong>{" "}
                {summarizeActions(preview.items)}
              </p>
            )}
          </div>
          {stale && (
            <p className="panel__error" role="alert">
              El repositorio o los datos cambiaron desde la vista previa. Se ha
              vuelto a leer: revisa los cambios y aplica de nuevo.
            </p>
          )}
          {previewer.error && (
            <p className="panel__error" role="alert">
              No se pudo leer la planificación: {previewer.error.message}
            </p>
          )}

          {plan !== null && preview !== null && (
            <div className="repo-plan__preview">
              <h3 className="relations__title">
                Importar en «{preview.projectName}»
              </h3>
              <p className="field__hint">
                Las asignaciones de agente no se importan desde un repositorio:
                las historias quedan como estén asignadas en la app.
              </p>
              {plan.foreignProject && (
                <p className="import__warning">
                  Esta planificación se exportó desde otro proyecto (por
                  ejemplo, el repositorio clonado en otra máquina). Se importa
                  igualmente en este proyecto: revisa los avisos.
                </p>
              )}
              <ImportPreviewChoices
                preview={preview}
                choices={choices}
                onChoose={(itemId, choice) => {
                  setChoices({ ...choices, [itemId]: choice });
                  applier.reset();
                  setStale(false);
                }}
              />
              {applyError !== null && (
                <p className="panel__error" role="alert">
                  No se pudo aplicar: {applyError}
                </p>
              )}
              <div className="import__actions">
                <button
                  type="button"
                  className="button"
                  aria-busy={applier.pending || undefined}
                  aria-describedby={!resolved ? `${id}-pending` : undefined}
                  disabled={busy || pendingCount === 0 || !resolved}
                  onClick={() => {
                    void handleApply();
                  }}
                >
                  {applier.pending ? "Aplicando…" : "Aplicar"}
                </button>
              </div>
              {!resolved && (
                <p id={`${id}-pending`} className="field__hint">
                  Elige una opción en cada conflicto para poder aplicar.
                </p>
              )}
            </div>
          )}

          {plan !== null && (
            <div className="repo-plan__export">
              <p id={`${id}-public`} className="field__hint">
                El paquete se guarda dentro del repositorio: si lo subes a un
                remoto público, quedan publicados los títulos, descripciones,
                criterios, nombres de los agentes asignados y motivos de
                bloqueo.
              </p>
              {!confirming && (
                <div className="import__actions">
                  <button
                    ref={exportRef}
                    type="button"
                    className="button button--secondary"
                    aria-describedby={`${id}-public`}
                    disabled={busy}
                    onClick={() => {
                      setConfirming(true);
                    }}
                  >
                    {plan.found
                      ? "Exportar al repositorio"
                      : "Exportar la planificación al repositorio"}
                  </button>
                </div>
              )}
              {confirming && (
                <div
                  className="repo__confirm"
                  role="group"
                  aria-label="Confirmar exportación"
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      // Escape cierra la confirmación, no el diálogo.
                      event.stopPropagation();
                      closeConfirm();
                    }
                  }}
                >
                  <p>
                    {plan.found
                      ? "Se sustituirá el contenido de "
                      : "Se creará la carpeta "}
                    <code>kanbania/</code> en «{repository.name}»
                    {plan.found ? " por" : " con"} la planificación actual de la
                    app. Solo se escribe en esa carpeta y no se hace commit:
                    revisa el cambio en Git.
                  </p>
                  {exporter.error && (
                    <p className="panel__error" role="alert">
                      No se pudo exportar: {exporter.error.message}
                    </p>
                  )}
                  <div className="import__actions">
                    <button
                      type="button"
                      className="button"
                      autoFocus
                      disabled={busy}
                      aria-busy={exporter.pending || undefined}
                      onClick={() => {
                        void handleExport();
                      }}
                    >
                      {exporter.pending ? "Exportando…" : "Exportar"}
                    </button>
                    <button
                      type="button"
                      className="button button--secondary"
                      disabled={exporter.pending}
                      onClick={closeConfirm}
                    >
                      Cancelar
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </ModalPortal>
  );
}
