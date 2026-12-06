// HU-021: cada agente ACP y cada ejecutor tienen nombre, etiqueta y agente asociados. Si el
// núcleo añade un agente o un ejecutor, esta prueba deja de compilar o de pasar.
import { describe, expect, it } from "vitest";
import type { AcpAgent } from "../../contracts/generated/AcpAgent";
import type { RunExecutor } from "../../contracts/generated/RunExecutor";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import {
  ACP_AGENT_NAME,
  OUTPUT_KIND_LABEL,
  PARTICIPANT_STATE_LABEL,
  RUN_STATE_LABEL,
  STREAM_LABEL,
  TEST_PROCESS_LABEL,
  acceptsInstruction,
  acpAgentOf,
  describeRunEvent,
  executorLabel,
  isActiveRun,
  isSessionEnding,
  runStatusLabel,
} from "./runFormat";

/** Ejecutor de ejemplo por cada `kind`; `satisfies` exige que estén todos. */
const EXAMPLES = {
  testProcess: { kind: "testProcess", scenario: "success" },
  claudeAcp: { kind: "claudeAcp" },
  codexAcp: { kind: "codexAcp" },
  codexLocal: { kind: "codexLocal" },
  claudeApiKey: { kind: "claudeApiKey" },
} as const satisfies {
  [K in RunExecutor["kind"]]: Extract<RunExecutor, { kind: K }>;
};

/** Agente esperado de cada ejecutor; `satisfies` exige todos los `kind`. */
const EXPECTED_AGENT = {
  testProcess: null,
  claudeAcp: "claudeCode",
  codexAcp: "codex",
  codexLocal: "codexLocal",
  claudeApiKey: "claudeCodeApiKey",
} as const satisfies Record<RunExecutor["kind"], AcpAgent | null>;

// Todo `AcpAgent` tiene un ejecutor (comprobación de tipos: `never` si no falta ninguno).
type Uncovered = Exclude<
  AcpAgent,
  (typeof EXPECTED_AGENT)[keyof typeof EXPECTED_AGENT]
>;
const everyAgentHasExecutor: [Uncovered] extends [never] ? true : false = true;

describe("agentes y ejecutores ACP", () => {
  it("cada agente tiene nombre y un ejecutor que lo lanza", () => {
    expect(everyAgentHasExecutor).toBe(true);
    const agents = Object.keys(ACP_AGENT_NAME) as AcpAgent[];
    expect(agents.sort()).toEqual([
      "claudeCode",
      "claudeCodeApiKey",
      "codex",
      "codexLocal",
    ]);
    for (const agent of agents) {
      expect(ACP_AGENT_NAME[agent]).not.toBe("");
      expect(Object.values(EXPECTED_AGENT)).toContain(agent);
    }
  });

  it("acpAgentOf y executorLabel cubren todos los ejecutores", () => {
    for (const [kind, executor] of Object.entries(EXAMPLES)) {
      const expected = EXPECTED_AGENT[kind as RunExecutor["kind"]];
      expect(acpAgentOf(executor)).toBe(expected);
      const label = executorLabel(executor);
      if (expected === null) expect(label).toBe(TEST_PROCESS_LABEL);
      // El modelo local se nombra entero (HU-037): no es otro adaptador ACP.
      else if (expected === "codexLocal")
        expect(label).toBe("Codex con modelo local");
      // HU-039: el mismo adaptador que Claude Code, pagado con clave.
      else if (expected === "claudeCodeApiKey")
        expect(label).toBe("Claude Code con clave de API");
      else expect(label).toBe(`${ACP_AGENT_NAME[expected]} (ACP)`);
    }
  });
});

describe("HU-048: sesión que espera una indicación", () => {
  const run = (
    fields: Partial<
      Pick<
        RunSummary,
        "state" | "startRequestedAt" | "cancelRequestedAt" | "endRequestedAt"
      >
    > = {},
  ) => ({
    state: "waiting_instruction" as RunSummary["state"],
    startRequestedAt: null,
    cancelRequestedAt: null,
    endRequestedAt: null,
    ...fields,
  });

  it("sigue activa, con su etiqueta, y solo entonces admite indicaciones", () => {
    expect(isActiveRun("waiting_instruction")).toBe(true);
    expect(RUN_STATE_LABEL.waiting_instruction).toBe("Esperando tu indicación");
    expect(PARTICIPANT_STATE_LABEL.waiting_instruction).toBe(
      "Esperando tu indicación",
    );
    expect(STREAM_LABEL.user).toBe("tú");
    expect(OUTPUT_KIND_LABEL.instruction).toBe("indicación");
    expect(runStatusLabel(run())).toBe("Esperando tu indicación");
    expect(acceptsInstruction(run())).toBe(true);
    expect(acceptsInstruction(run({ state: "running" }))).toBe(false);
  });

  it("cancelar manda sobre terminar la sesión; un fin pedido solo cuenta con el intento activo", () => {
    const ending = run({ endRequestedAt: "2026-12-05T10:00:00Z" });
    expect(runStatusLabel(ending)).toBe("Terminando la sesión");
    expect(isSessionEnding(ending)).toBe(true);
    expect(acceptsInstruction(ending)).toBe(false);
    const cancelling = run({
      endRequestedAt: "2026-12-05T10:00:00Z",
      cancelRequestedAt: "2026-12-05T10:00:01Z",
    });
    expect(runStatusLabel(cancelling)).toBe("Cancelación solicitada");
    expect(acceptsInstruction(cancelling)).toBe(false);
    const done = run({
      state: "completed",
      endRequestedAt: "2026-12-05T10:00:00Z",
    });
    expect(runStatusLabel(done)).toBe("Completado");
    expect(isSessionEnding(done)).toBe(false);
  });

  it("describe los eventos de indicaciones, turnos y fin de sesión", () => {
    expect(
      describeRunEvent({
        kind: "instruction_sent",
        number: 2,
        sha256: "ab".repeat(32),
        chars: 120,
      }),
    ).toBe("Indicación #2 enviada (120 caracteres)");
    expect(
      describeRunEvent({
        kind: "instruction_sent",
        number: 1,
        sha256: "ab".repeat(32),
        chars: 1,
      }),
    ).toBe("Indicación #1 enviada (1 carácter)");
    expect(
      describeRunEvent({ kind: "instruction_delivered", number: 2, turn: 3 }),
    ).toBe("Indicación #2 entregada al agente (turno 3)");
    expect(describeRunEvent({ kind: "turn_ended", turn: 3 })).toBe(
      "Turno 3 terminado",
    );
    expect(describeRunEvent({ kind: "session_end_requested" })).toBe(
      "Se pidió terminar la sesión",
    );
  });
});
