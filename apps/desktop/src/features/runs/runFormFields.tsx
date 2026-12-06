// Campos compartidos por los formularios que crean intentos: «Preparar intento» (HU-017) y
// «Empezar a trabajar» desde la Mesa (HU-049). Son controlados: el estado y el envío viven en
// cada formulario.
import type { Agent } from "../../contracts/generated/Agent";
import type { AgentRef } from "../../contracts/generated/AgentRef";
import type { UiError } from "../../shared/ipc/commands";
import { FieldError } from "../../shared/ui/FieldError";
import { PixelAvatar } from "../team/PixelAvatar";
import { COST_LIMIT_HINT } from "./costLimit";

/** Igual que `MAX_RUN_SUBAGENTS` del núcleo (HU-031). */
export const MAX_RUN_SUBAGENTS = 8;

/** Formato de los contadores de caracteres. */
export const charCount = new Intl.NumberFormat("es");

/** Puntos de código, como `chars().count()` en el núcleo (no unidades UTF-16 ni grafemas). */
export function countChars(text: string): number {
  let n = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    // Un par sustituto (alto + bajo) es un solo punto de código.
    if (code >= 0xdc00 && code <= 0xdfff && i > 0) {
      const prev = text.charCodeAt(i - 1);
      if (prev >= 0xd800 && prev <= 0xdbff) continue;
    }
    n += 1;
  }
  return n;
}

/** El núcleo rechaza como subagente a un agente sin rol ni especialidad. */
export function canBeSubagent(agent: Agent): boolean {
  return agent.role.trim() !== "" || agent.specialty.trim() !== "";
}

/**
 * Lo que se envía es lo que se ve marcado: nunca el agente del intento, ni uno que ya no
 * cumpla las condiciones o no esté en el Equipo cargado.
 */
export function visibleSubagents(
  picked: readonly string[],
  agents: readonly Agent[] | null,
  runAgentId: string | null,
): string[] {
  return picked.filter((pickedId) => {
    const agent = agents?.find((a) => a.id === pickedId);
    return (
      agent !== undefined && agent.id !== runAgentId && canBeSubagent(agent)
    );
  });
}

/** Especialidad y rol en una línea (datos de la persona, texto plano). */
function describeProfile(agent: Agent): string {
  const parts = [
    agent.specialty.trim() === ""
      ? null
      : `Especialidad: ${agent.specialty.trim()}.`,
    agent.role.trim() === "" ? null : `Rol: ${agent.role.trim()}.`,
  ].filter((part) => part !== null);
  return parts.length === 0 ? "Sin rol ni especialidad." : parts.join(" ");
}

interface AgentSelectProps {
  /** Prefijo de ids del formulario (`useId`). */
  id: string;
  /**
   * Agente asignado a la historia (opción por defecto); `null` si no hay y `undefined` si aún no
   * se sabe (cargando o error).
   */
  assigned: AgentRef | null | undefined;
  agents: Agent[] | null;
  /** Agente elegido; «» = el asignado a la historia (el núcleo lo usa por defecto). */
  value: string;
  error: UiError | null;
  onChange: (agentId: string) => void;
}

/** «Agente del intento»: por defecto, el asignado a la historia. */
export function AgentSelect({
  id,
  assigned,
  agents,
  value,
  error,
  onChange,
}: AgentSelectProps) {
  // Lo elegido sigue en la lista aunque pase a ser el asignado: lo enviado es lo que se ve.
  const others = (agents ?? []).filter(
    (a) => a.id !== assigned?.id || a.id === value,
  );
  return (
    <div className="field">
      <label htmlFor={`${id}-agent`}>Agente del intento</label>
      <select
        id={`${id}-agent`}
        value={value}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? `${id}-agent-error` : undefined}
        onChange={(event) => {
          onChange(event.target.value);
        }}
      >
        <option value="">
          {assigned === undefined
            ? "Asignado a la historia"
            : assigned === null
              ? "Asignado a la historia (no hay ninguno)"
              : `Asignado a la historia: A-${String(assigned.number)} ${assigned.name}`}
        </option>
        {others.map((a) => (
          <option key={a.id} value={a.id}>
            A-{a.number} {a.name}
          </option>
        ))}
      </select>
      <FieldError id={`${id}-agent-error`} error={error} />
    </div>
  );
}

interface SubagentPickerProps {
  id: string;
  agents: Agent[] | null;
  /** Agente del intento (no puede ser su propio subagente); `null` si no se sabe. */
  runAgentId: string | null;
  /** Subagentes visibles marcados (ya filtrados con `visibleSubagents`). */
  selected: string[];
  error: UiError | null;
  onChange: (next: string[]) => void;
}

/** Agentes del Equipo que el coordinador podrá usar como subagentes (HU-031). */
export function SubagentPicker({
  id,
  agents,
  runAgentId,
  selected,
  error,
  onChange,
}: SubagentPickerProps) {
  const atLimit = selected.length >= MAX_RUN_SUBAGENTS;
  const hasCandidates = (agents ?? []).some((a) => a.id !== runAgentId);
  return (
    <fieldset
      className="field subagent-picker"
      aria-describedby={
        error
          ? `${id}-subagents-hint ${id}-subagents-error`
          : `${id}-subagents-hint`
      }
    >
      <legend>Subagentes del Equipo (opcional)</legend>
      <span id={`${id}-subagents-hint`} className="field__hint">
        Agentes del Equipo que el coordinador podrá usar como subagentes, como
        mucho {MAX_RUN_SUBAGENTS}. Solo se usan con Claude Code; con Codex o el
        proceso de prueba se ignoran.
      </span>
      {agents === null ? (
        <p className="panel__muted">
          Los agentes del Equipo aún no están disponibles.
        </p>
      ) : !hasCandidates ? (
        <p className="panel__muted">
          No hay otros agentes en el Equipo: créalos en «Equipo» para usarlos
          como subagentes.
        </p>
      ) : (
        <>
          <ul className="subagent-picker__list">
            {agents.map((agent) => {
              const checked = selected.includes(agent.id);
              const reason =
                agent.id === runAgentId
                  ? "Es el agente del intento: no puede ser su propio subagente."
                  : !canBeSubagent(agent)
                    ? "No se puede elegir: necesita rol o especialidad (añádelos en «Equipo»)."
                    : atLimit && !checked
                      ? `No se puede elegir: ya hay ${String(MAX_RUN_SUBAGENTS)} subagentes, el máximo.`
                      : null;
              const optionId = `${id}-subagent-${agent.id}`;
              return (
                <li key={agent.id} className="subagent-picker__item">
                  <PixelAvatar
                    spec={agent.avatar}
                    name={agent.name}
                    size={32}
                    decorative
                  />
                  <div className="subagent-picker__body">
                    <label className="checkbox subagent-picker__option">
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={reason !== null}
                        aria-describedby={`${optionId}-about`}
                        onChange={(event) => {
                          const on = event.target.checked;
                          // Se parte de lo visible: lo marcado que ya no se puede enviar se olvida.
                          onChange(
                            on
                              ? [...selected, agent.id]
                              : selected.filter((s) => s !== agent.id),
                          );
                        }}
                      />
                      A-{agent.number} {agent.name}
                    </label>
                    <span id={`${optionId}-about`} className="field__hint">
                      {describeProfile(agent)}
                      {reason !== null && ` ${reason}`}
                    </span>
                  </div>
                </li>
              );
            })}
          </ul>
          <p className="field__hint" role="status">
            {selected.length === 0
              ? "Ningún subagente elegido."
              : `${String(selected.length)} de ${String(MAX_RUN_SUBAGENTS)} subagentes elegidos.`}
          </p>
        </>
      )}
      <FieldError id={`${id}-subagents-error`} error={error} />
    </fieldset>
  );
}

interface CostLimitFieldProps {
  id: string;
  /** Texto que se ve en el campo. */
  value: string;
  /** Aún no se sabe el tope por defecto: el campo espera. */
  loading: boolean;
  /** No se pudo leer el tope por defecto de la configuración. */
  failed: boolean;
  error: UiError | null;
  /** Cuándo queda fijado («al preparar el intento», «al empezar»…). */
  fixedWhen: string;
  onChange: (text: string) => void;
}

/** Tope de gasto del intento (HU-038), prellenado con el de la configuración. */
export function CostLimitField({
  id,
  value,
  loading,
  failed,
  error,
  fixedWhen,
  onChange,
}: CostLimitFieldProps) {
  return (
    <div className="field">
      <label htmlFor={`${id}-cost-limit`}>Tope de gasto (USD)</label>
      <input
        id={`${id}-cost-limit`}
        type="text"
        inputMode="decimal"
        autoComplete="off"
        value={value}
        disabled={loading}
        aria-invalid={error ? true : undefined}
        aria-describedby={
          error
            ? `${id}-cost-limit-hint ${id}-cost-limit-error`
            : `${id}-cost-limit-hint`
        }
        onChange={(event) => {
          onChange(event.target.value);
        }}
      />
      <span id={`${id}-cost-limit-hint`} className="field__hint">
        {COST_LIMIT_HINT} El proceso de prueba no gasta. Al alcanzarlo, el
        intento se cancela y queda «Fallido». Se fija {fixedWhen} y no se puede
        cambiar después.
        {loading && " Leyendo el tope por defecto…"}
        {failed &&
          " No se pudo leer el tope por defecto de «Sistema»: escribe uno si lo quieres."}
      </span>
      <FieldError id={`${id}-cost-limit-error`} error={error} />
    </div>
  );
}
