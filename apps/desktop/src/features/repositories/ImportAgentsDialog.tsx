import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { AgentCandidate } from "../../contracts/generated/AgentCandidate";
import type { ImportAgentsResult } from "../../contracts/generated/ImportAgentsResult";
import type { RepositoryAgentScan } from "../../contracts/generated/RepositoryAgentScan";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import {
  importRepositoryAgents,
  newRequestId,
  scanRepositoryAgents,
} from "../../shared/ipc/commands";
import { useMutation } from "../../shared/ipc/useMutation";
import { ModalPortal } from "../../shared/ui/ModalLayer";
import { keepFocusInside } from "../runs/RunConversationDialog";
import { PixelAvatar } from "../team/PixelAvatar";

interface Props {
  projectId: string;
  repository: RepositoryLink;
  /** Lo que encontró la búsqueda que abre el diálogo; `null` si falló. */
  initialScan: RepositoryAgentScan | null;
  /** Por qué falló esa búsqueda. */
  initialError?: string;
  onClose: () => void;
}

type SkipReason = ImportAgentsResult["skipped"][number]["reason"];

const SKIP_LABEL: Record<SkipReason, string> = {
  changed: "el archivo cambió desde la vista previa",
  missing: "el archivo ya no está",
  invalid: "ya no pasa las validaciones del Equipo",
  exists: "ya hay un agente con ese nombre",
};

/** Hay algo que enseñar a la persona tras vincular (agentes o configuración de Codex). */
export function scanHasFindings(scan: RepositoryAgentScan): boolean {
  return scan.candidates.length > 0 || scan.codexConfig;
}

/**
 * Importar al Equipo los agentes definidos en un repositorio (HU-047). Es una copia con
 * revisión previa: nada se crea sin que la persona lo elija, y todo lo que viene del
 * repositorio se muestra como texto plano (dato no confiable).
 */
export function ImportAgentsDialog({
  projectId,
  repository,
  initialScan,
  initialError,
  onClose,
}: Props) {
  const id = useId();
  const titleRef = useRef<HTMLHeadingElement>(null);
  const [scan, setScan] = useState<RepositoryAgentScan | null>(initialScan);
  const [firstError, setFirstError] = useState(initialError);
  // Nada va marcado de antemano: importar exige elegir cada agente tras verlo.
  const [chosen, setChosen] = useState<ReadonlySet<string>>(
    () => new Set<string>(),
  );
  const [result, setResult] = useState<ImportAgentsResult | null>(null);
  const requestId = useRef(newRequestId());
  const search = useMutation(scanRepositoryAgents);
  const bring = useMutation(importRepositoryAgents);
  const searchAgents = search.mutate;

  const rescan = useCallback(async () => {
    setFirstError(undefined);
    const found = await searchAgents({
      projectId,
      repositoryId: repository.id,
    });
    if (!found.ok) return;
    setScan(found.value);
    requestId.current = newRequestId();
    setChosen(new Set<string>());
  }, [searchAgents, projectId, repository.id]);

  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  useEffect(() => {
    function onKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key === "Escape") onClose();
    }
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  function toggle(file: string) {
    const next = new Set(chosen);
    if (next.has(file)) next.delete(file);
    else next.add(file);
    setChosen(next);
    requestId.current = newRequestId();
    bring.reset();
  }

  async function handleImport() {
    if (scan === null) return;
    const selections = scan.candidates
      .filter((candidate) => chosen.has(candidate.file))
      .map(({ file, contentHash }) => ({ file, contentHash }));
    const imported = await bring.mutate({
      requestId: requestId.current,
      projectId,
      repositoryId: repository.id,
      selections,
    });
    if (!imported.ok) return;
    setResult(imported.value);
    // Lo importado pasa a «ya está en el Equipo»; no queda nada marcado.
    await rescan();
  }

  const busy = search.pending || bring.pending;
  const scanError = search.error?.message ?? firstError;
  const count = chosen.size;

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
              Agentes de «{repository.name}»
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
            La app lee <code>.claude/agents</code> sin ejecutar nada. Son
            instrucciones escritas por otros: revísalas antes de elegir. Lo que
            elijas se copia al Equipo: cambiar después el archivo no cambia el
            agente, y los intentos siguen sin leer las definiciones del
            repositorio.
          </p>

          {scan?.codexConfig === true && (
            <p className="import__warning">
              Este repositorio tiene configuración de Codex (<code>.codex</code>
              ). No se importa ni se ejecuta y, mientras exista, la app no lanza
              Codex en él.
            </p>
          )}

          <div role="status" aria-live="polite" className="import__status">
            {search.pending && scan === null && (
              <p className="panel__muted">Buscando agentes…</p>
            )}
            {scan !== null && scan.candidates.length === 0 && (
              <p className="panel__muted">
                No hay agentes en <code>.claude/agents</code>.
              </p>
            )}
            {scan !== null && !scan.complete && (
              <p className="panel__muted">
                La lectura no terminó a tiempo: la lista puede estar incompleta.
              </p>
            )}
            {scan?.truncated === true && (
              <p className="panel__muted">
                Hay más archivos de los que se leen de una vez: solo se muestran
                los primeros.
              </p>
            )}
            {scan !== null && scan.skippedFiles > 0 && (
              <p className="panel__muted">
                Archivos omitidos por su nombre: {scan.skippedFiles}.
              </p>
            )}
            {result !== null && <ImportSummary result={result} />}
          </div>
          {scanError !== undefined && (
            <p className="panel__error" role="alert">
              No se pudo leer el repositorio: {scanError}
            </p>
          )}

          {scan !== null && scan.candidates.length > 0 && (
            <ul role="list" className="import__list">
              {scan.candidates.map((candidate) => (
                <Candidate
                  key={candidate.file}
                  candidate={candidate}
                  checked={chosen.has(candidate.file)}
                  disabled={busy}
                  onToggle={() => {
                    toggle(candidate.file);
                  }}
                />
              ))}
            </ul>
          )}

          {bring.error && (
            <p className="panel__error" role="alert">
              No se pudo importar: {bring.error.message}
            </p>
          )}
          <div className="import__actions">
            <button
              type="button"
              className="button"
              disabled={busy || count === 0}
              aria-busy={bring.pending || undefined}
              onClick={() => {
                void handleImport();
              }}
            >
              {bring.pending
                ? "Importando…"
                : count === 1
                  ? "Importar 1 agente"
                  : `Importar ${String(count)} agentes`}
            </button>
            <button
              type="button"
              className="button button--secondary"
              disabled={busy}
              onClick={() => {
                setResult(null);
                void rescan();
              }}
            >
              {search.pending ? "Buscando…" : "Volver a buscar"}
            </button>
          </div>
        </div>
      </div>
    </ModalPortal>
  );
}

/** Tamaño de las instrucciones, a la vista sin desplegar nada. */
function instructionsSize(text: string): string {
  if (text === "") return "Vacías: las generará la app";
  const chars = Array.from(text).length;
  const lines = text.split("\n").length;
  return `${String(chars)} caracteres en ${String(lines)} ${lines === 1 ? "línea" : "líneas"}: léelas antes de importar`;
}

function ImportSummary({ result }: { result: ImportAgentsResult }) {
  return (
    <div className="import__summary">
      {result.created.length > 0 && (
        <p className="notice">
          Añadidos al Equipo:{" "}
          {result.created.map((agent) => agent.name).join(", ")}. Puedes cambiar
          su avatar y sus datos en Equipo.
        </p>
      )}
      {result.skipped.length > 0 && (
        <ul className="import__skipped">
          {result.skipped.map((skipped) => (
            <li key={skipped.file}>
              <code>{skipped.file}</code> no se importó:{" "}
              {SKIP_LABEL[skipped.reason]}.
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Candidate({
  candidate,
  checked,
  disabled,
  onToggle,
}: {
  candidate: AgentCandidate;
  checked: boolean;
  disabled: boolean;
  onToggle: () => void;
}) {
  const id = useId();
  const { status } = candidate;
  const ready = status.kind === "ready";
  return (
    <li className="import__item">
      <div className="import__head">
        <PixelAvatar
          spec={candidate.avatar}
          name={candidate.name}
          size={40}
          decorative
        />
        <label className="checkbox import__choice" htmlFor={`${id}-pick`}>
          <input
            id={`${id}-pick`}
            type="checkbox"
            checked={ready && checked}
            disabled={!ready || disabled}
            aria-describedby={`${id}-state`}
            onChange={onToggle}
          />
          <span className="item-list__name">{candidate.name}</span>
        </label>
        <span
          id={`${id}-state`}
          className={`badge ${ready ? "badge--ok" : "badge--warn"}`}
        >
          {status.kind === "ready" && "Se puede importar"}
          {status.kind === "exists" && "Ya está en el Equipo"}
          {status.kind === "invalid" && "No se puede importar"}
        </span>
      </div>
      {status.kind === "invalid" && (
        <p className="import__reason">{status.reason}</p>
      )}
      <dl className="import__fields">
        <dt>Archivo</dt>
        <dd>
          <code>{candidate.file}</code>
        </dd>
        <dt>Rol</dt>
        <dd>
          {candidate.role === "" ? "Sin rol" : candidate.role}
          {candidate.roleTruncated && " (recortado a 60 caracteres)"}
        </dd>
        <dt>Instrucciones</dt>
        <dd>{instructionsSize(candidate.instructions)}</dd>
      </dl>
      <details className="import__details">
        <summary>Ver descripción e instrucciones</summary>
        <p className="import__label">Descripción del archivo</p>
        <pre className="import__text">
          {candidate.description === "" ? "(vacía)" : candidate.description}
        </pre>
        <p className="import__label">Instrucciones</p>
        <pre className="import__text">
          {candidate.instructions === ""
            ? "(vacías: las generará la app)"
            : candidate.instructions}
        </pre>
      </details>
    </li>
  );
}
