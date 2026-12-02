// Lo que se dice de un intento en marcha (`FloorRun`), igual en el edificio (HU-034) y en las
// tarjetas del tablero (HU-035): estado en texto y quién participa.
import type { Agent } from "../../contracts/generated/Agent";
import type { FloorRun } from "../../contracts/generated/FloorRun";

export function plural(count: number, one: string, many: string): string {
  return `${String(count)} ${count === 1 ? one : many}`;
}

/** Insignia del estado: verde si trabaja, ámbar si espera permiso, neutra si se cancela. */
export function runBadgeClass(run: FloorRun): string {
  if (run.cancelRequested) return "badge";
  return run.waitingApproval ? "badge badge--warn" : "badge badge--ok";
}

/**
 * Estado de un intento en marcha. «Espera permiso» sale solo de `waitingApproval` (una
 * petición vigente), no de `state`, que puede ir un paso por detrás.
 */
export function runStatus(run: FloorRun): string {
  // Cancelación pedida que el supervisor aún no ha atendido: manda sobre lo demás.
  if (run.cancelRequested) return "Cancelando";
  if (run.waitingApproval) return "Espera permiso";
  return run.state === "preparing" ? "Preparando" : "En ejecución";
}

export interface RunPeople {
  coordinator: { name: string; agent: Agent | null };
  /** Subagentes del Equipo que figuran trabajando, ya resueltos. */
  subagents: Agent[];
  /** Identificadores de subagentes del Equipo que no se encuentran en él. */
  unknownSubagents: number;
  generic: number;
}

export function runPeople(run: FloorRun, team: Agent[] | null): RunPeople {
  const find = (id: string) => team?.find((a) => a.id === id) ?? null;
  const agent = find(run.agentId);
  const subagents = run.workingSubagentIds
    .map(find)
    .filter((a): a is Agent => a !== null);
  return {
    coordinator: {
      name: `${agent?.name ?? run.agentName} (A-${String(agent?.number ?? run.agentNumber)})`,
      agent,
    },
    subagents,
    unknownSubagents: run.workingSubagentIds.length - subagents.length,
    generic: run.workingGenericSubagents,
  };
}

export const agentLabel = (agent: Agent) =>
  `${agent.name} (A-${String(agent.number)})`;

/** Subagentes que trabajan ahora, en texto («Beto (A-2), 1 del Equipo, 2 genéricos»). */
export function subagentsText(people: RunPeople): string | null {
  const parts = people.subagents.map(agentLabel);
  if (people.unknownSubagents > 0)
    parts.push(`${String(people.unknownSubagents)} del Equipo`);
  if (people.generic > 0)
    parts.push(plural(people.generic, "genérico", "genéricos"));
  return parts.length === 0 ? null : parts.join(", ");
}
