import { useCallback, useRef, useState } from "react";
import type { RepositoryAgentScan } from "../../contracts/generated/RepositoryAgentScan";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import type { RepositoryPlan } from "../../contracts/generated/RepositoryPlan";
import {
  linkRepository,
  listRepositories,
  newRequestId,
  previewRepositoryPlan,
  scanRepositoryAgents,
  toUiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { FolderField } from "./FolderField";
import { ImportAgentsDialog, scanHasFindings } from "./ImportAgentsDialog";
import { RepositoryItem } from "./RepositoryItem";
import { RepositoryPlanDialog } from "./RepositoryPlanDialog";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";

interface Props {
  projectId: string;
}

export function RepositoriesSection({ projectId }: Props) {
  const load = useCallback(() => listRepositories(projectId), [projectId]);
  const { state, run } = useIpcResource(load);
  const [path, setPath] = useState("");
  const requestId = useRef(newRequestId());
  const link = useMutation(linkRepository);
  useUnsavedChangesGuard(path.trim() !== "");
  const [announcement, setAnnouncement] = useState("");
  const titleRef = useRef<HTMLHeadingElement>(null);
  // Diálogo de importar agentes (HU-047): tras vincular, solo si se encontró algo.
  const [importing, setImporting] = useState<{
    repository: RepositoryLink;
    scan: RepositoryAgentScan | null;
    error?: string;
  } | null>(null);
  // Diálogo de planificación del repositorio (HU-050). Al vincular, si el repositorio trae
  // `kanbania/`, se abre primero y, al cerrarlo, el de agentes si había alguno.
  const [planning, setPlanning] = useState<{
    repository: RepositoryLink;
    plan?: RepositoryPlan;
    /** Lo que encontró la búsqueda de agentes al vincular: se abre al cerrar este. */
    thenAgents?: RepositoryAgentScan;
  } | null>(null);

  // A petición, desde la fila de un repositorio: el diálogo se abre con lo encontrado (o con
  // el error, para poder reintentar desde él).
  async function handleFindAgents(repository: RepositoryLink) {
    setAnnouncement(`Buscando agentes en «${repository.name}»…`);
    try {
      const scan = await scanRepositoryAgents({
        projectId,
        repositoryId: repository.id,
      });
      setImporting({ repository, scan });
    } catch (caught) {
      setImporting({
        repository,
        scan: null,
        error: toUiError(caught).message,
      });
    }
    setAnnouncement("");
  }

  // Recarga conservando la lista visible: sin parpadeo ni anuncio de "comprobando".
  const reload = useCallback(() => {
    run(load, { keepData: true });
  }, [run, load]);

  async function handleLink() {
    const result = await link.mutate({
      requestId: requestId.current,
      projectId,
      path,
    });
    if (result.ok) {
      requestId.current = newRequestId();
      setPath("");
      setAnnouncement(`Repositorio «${result.value.name}» vinculado.`);
      reload();
      // Buscar planificación (`kanbania/`) y agentes en el repositorio (solo lectura). Si una
      // lectura falla o no hay nada, el vínculo ya está hecho: se puede abrir después desde
      // su fila.
      const repository = result.value;
      const target = { projectId, repositoryId: repository.id };
      const [plan, scan] = await Promise.allSettled([
        previewRepositoryPlan(target),
        scanRepositoryAgents(target),
      ]);
      const agents =
        scan.status === "fulfilled" && scanHasFindings(scan.value)
          ? scan.value
          : undefined;
      if (plan.status === "fulfilled" && plan.value.found) {
        setPlanning({ repository, plan: plan.value, thenAgents: agents });
      } else if (agents) {
        setImporting({ repository, scan: agents });
      }
    }
  }

  return (
    <section className="panel" aria-labelledby="repositories-title">
      <h2
        id="repositories-title"
        className="panel__title"
        ref={titleRef}
        tabIndex={-1}
      >
        Repositorios
      </h2>

      <form
        className="form-row"
        aria-label="Vincular repositorio"
        onSubmit={(event) => {
          event.preventDefault();
          void handleLink();
        }}
      >
        <FolderField
          label="Carpeta del repositorio"
          value={path}
          error={link.error}
          onChange={(value) => {
            setPath(value);
            requestId.current = newRequestId();
            link.reset();
          }}
        />
        <button type="submit" className="button" disabled={link.pending}>
          {link.pending ? "Vinculando…" : "Vincular"}
        </button>
      </form>
      <p className="panel__hint">
        Kanban IA solo lee el repositorio para comprobarlo. Solo escribe en su
        carpeta <code>kanbania/</code> cuando exportas la planificación, y nunca
        hace commit.
      </p>

      <div role="status" aria-live="polite" className="visually-hidden">
        {announcement}
      </div>
      <div role="status" aria-live="polite">
        {state.status === "loading" && (
          <p className="panel__muted">Comprobando repositorios…</p>
        )}
        {state.status === "error" && (
          <p className="panel__error">{state.message}</p>
        )}
        {state.status === "ready" && state.data.length === 0 && (
          <p className="panel__muted">
            Este proyecto aún no tiene repositorios vinculados.
          </p>
        )}
      </div>

      {state.status === "ready" && state.data.length > 0 && (
        <ul className="item-list">
          {state.data.map((repository) => (
            <RepositoryItem
              key={repository.id}
              projectId={projectId}
              repository={repository}
              onChanged={(message) => {
                setAnnouncement(message);
                reload();
                // El elemento puede desaparecer (desvincular): llevar el foco a un lugar estable.
                titleRef.current?.focus();
              }}
              onStale={reload}
              onImportAgents={() => {
                void handleFindAgents(repository);
              }}
              onOpenPlan={() => {
                setPlanning({ repository });
              }}
            />
          ))}
        </ul>
      )}

      {planning !== null && (
        <RepositoryPlanDialog
          key={planning.repository.id}
          projectId={projectId}
          repository={planning.repository}
          initialPlan={planning.plan}
          onClose={() => {
            const { repository, thenAgents } = planning;
            setPlanning(null);
            if (thenAgents) {
              setImporting({ repository, scan: thenAgents });
            } else {
              titleRef.current?.focus();
            }
          }}
        />
      )}

      {importing !== null && (
        <ImportAgentsDialog
          key={importing.repository.id}
          projectId={projectId}
          repository={importing.repository}
          initialScan={importing.scan}
          initialError={importing.error}
          onClose={() => {
            setImporting(null);
            titleRef.current?.focus();
          }}
        />
      )}
    </section>
  );
}
