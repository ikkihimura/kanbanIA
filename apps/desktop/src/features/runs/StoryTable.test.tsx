// HU-032: mesa de la historia. Escena con los participantes del intento en marcha (o del
// último terminado), globos de pensamiento y agentes externos con reclamo por MCP.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../../contracts/generated/Agent";
import type { RunActivityChange } from "../../contracts/generated/RunActivityChange";
import type { RunChange } from "../../contracts/generated/RunChange";
import type { RunDetail } from "../../contracts/generated/RunDetail";
import type { ErrorPayload } from "../../contracts/generated/ErrorPayload";
import type { RunExecutor } from "../../contracts/generated/RunExecutor";
import type { RunInstruction } from "../../contracts/generated/RunInstruction";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import type { RunParticipant } from "../../contracts/generated/RunParticipant";
import type { RunSettings } from "../../contracts/generated/RunSettings";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import type { StoryClaim } from "../../contracts/generated/StoryClaim";
import type { StoryRelations } from "../../contracts/generated/StoryRelations";
import * as commands from "../../shared/ipc/commands";
import type { RunState } from "../../contracts/generated/RunState";
import { OUTPUT_POLL_MS } from "./RunOutputPanel";
import {
  CLAUDE_ACP_LABEL,
  CLAUDE_API_KEY_LABEL,
  TEST_PROCESS_LABEL,
} from "./runFormat";
import { StoryTable, pickTableRun } from "./StoryTable";
import { RUN_ACTIVITY_BATCH_MS } from "./useRunActivity";
import { RUN_CHANGE_BATCH_MS } from "./useRunChanges";

// Solo se simulan las llamadas IPC; errores y helpers son los reales.
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  listStoryRuns: vi.fn(),
  getRun: vi.fn(),
  getRunParticipants: vi.fn(),
  listAgents: vi.fn(),
  listActiveClaims: vi.fn(),
  onRunActivity: vi.fn(),
  onRunChange: vi.fn(),
  sendRunInstruction: vi.fn(),
  endRunSession: vi.fn(),
  getRunSettings: vi.fn(),
  setUnsavedChanges: vi.fn(),
  startNewRun: vi.fn(),
  getStoryRelations: vi.fn(),
  listRepositories: vi.fn(),
  getCodexHomeStatus: vi.fn(),
  getApiKeyStatus: vi.fn(),
}));

const mocked = vi.mocked(commands);

const activityHandlers = new Set<(change: RunActivityChange) => void>();
const changeHandlers = new Set<(change: RunChange) => void>();

async function sleep(ms: number): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
  });
}

function summary(overrides: Partial<RunSummary> = {}): RunSummary {
  return {
    id: "r1",
    projectId: "p1",
    storyId: "s1",
    number: 1,
    state: "running",
    agentId: "a1",
    agentNumber: 1,
    agentName: "Nombre del intento",
    createdAt: "2026-11-30T10:00:00Z",
    updatedAt: "2026-11-30T10:00:00Z",
    endedAt: null,
    endReason: null,
    usage: {
      inputTokens: null,
      outputTokens: null,
      costUsdMicros: null,
      cachedInputTokens: null,
    },
    lastSequence: 3,
    snapshotSha256: "ab".repeat(32),
    startRequestedAt: null,
    cancelRequestedAt: null,
    waitingInstructionSince: null,
    endRequestedAt: null,
    turn: 1,
    costLimitUsdMicros: null,
    ...overrides,
  };
}

function detail(
  run: RunSummary,
  executor: RunExecutor | null,
  instructions: RunInstruction[] = [],
): RunDetail {
  return {
    run,
    instructions,
    startRequest:
      executor === null
        ? null
        : {
            repositoryId: "g1",
            executor,
            requestedAt: "2026-11-30T10:00:00Z",
            dispatchedAt: "2026-11-30T10:00:01Z",
            voidedAt: null,
          },
  } as unknown as RunDetail;
}

function participant(
  index: number,
  fields: Partial<RunParticipant> = {},
): RunParticipant {
  return {
    index,
    declaredType: null,
    description: null,
    state: "working",
    activity: null,
    activityKind: null,
    startedAtMs: 1,
    endedAtMs: null,
    agentId: null,
    ...fields,
  };
}

function teamAgent(id: string, number: number, name: string): Agent {
  return {
    id,
    number,
    name,
    role: "Rol",
    provider: "",
    model: "",
    capabilities: [],
    avatar: {
      head: 2,
      skin: 6,
      eyes: 4,
      mouth: 3,
      hair: 6,
      hairColor: 7,
      accessory: 5,
      background: 3,
    },
    specialty: "",
    instructions: "",
    assignedStories: 0,
    revision: 1,
  };
}

function claim(agentId: string, storyId = "s1"): StoryClaim {
  return {
    claimId: `c-${agentId}-${storyId}`,
    storyId,
    storyNumber: 7,
    owner: { agentId, agentNumber: 4, agentName: "Nombre del reclamo" },
    claimedAt: "2026-11-30T10:00:00Z",
    expiresAt: "2999-01-01T00:00:00Z",
    renewedAt: null,
  };
}

const TEAM = [
  teamAgent("a1", 1, "Ada"),
  teamAgent("a2", 2, "Beto"),
  teamAgent("a4", 4, "Dora"),
];

const ACTIVE_SCENE: RunParticipant[] = [
  participant(0, { activity: "Reparto el trabajo", activityKind: "thought" }),
  participant(1, {
    declaredType: "beto",
    agentId: "a2",
    activity: "Read <b>x</b>",
    activityKind: "tool",
  }),
  participant(2, {
    declaredType: "Ada",
    state: "waiting_permission",
    activity: "Write nota.md",
    activityKind: "tool",
  }),
  participant(3, { state: "finished", endedAtMs: 9 }),
  participant(4),
];

function setup(options: {
  runs?: RunSummary[];
  executor?: RunExecutor | null;
  participants?: RunParticipant[];
  claims?: StoryClaim[];
  overflow?: boolean;
  visible?: boolean;
  instructions?: RunInstruction[];
}) {
  const runs = options.runs ?? [summary()];
  mocked.listStoryRuns.mockResolvedValue(runs);
  mocked.getRun.mockImplementation((_project, runId) => {
    const run = runs.find((r) => r.id === runId);
    if (!run) return Promise.reject(new Error("no existe"));
    return Promise.resolve(
      detail(
        run,
        options.executor === undefined
          ? { kind: "claudeAcp" }
          : options.executor,
        options.instructions,
      ),
    );
  });
  mocked.getRunParticipants.mockResolvedValue({
    participants: options.participants ?? [],
    overflow: options.overflow ?? false,
  });
  mocked.listActiveClaims.mockResolvedValue(options.claims ?? []);
  return render(
    <StoryTable
      projectId="p1"
      storyId="s1"
      visible={options.visible ?? true}
    />,
  );
}

function seat(items: HTMLElement[], position: number): HTMLElement {
  const found = items[position];
  if (found === undefined) throw new Error("falta el asiento");
  return found;
}

beforeEach(() => {
  vi.clearAllMocks();
  activityHandlers.clear();
  changeHandlers.clear();
  mocked.listAgents.mockResolvedValue(TEAM);
  mocked.setUnsavedChanges.mockResolvedValue(undefined);
  mocked.getRunSettings.mockResolvedValue({ idleMinutes: 10 } as RunSettings);
  mocked.onRunActivity.mockImplementation((handler) => {
    activityHandlers.add(handler);
    return Promise.resolve(() => {
      activityHandlers.delete(handler);
    });
  });
  mocked.onRunChange.mockImplementation((handler) => {
    changeHandlers.add(handler);
    return Promise.resolve(() => {
      changeHandlers.delete(handler);
    });
  });
});

afterEach(() => {
  vi.useRealTimers();
});

function emitRunChange(change: RunChange): void {
  act(() => {
    for (const handler of changeHandlers) handler(change);
  });
}

function emitActivity(runId: string): void {
  act(() => {
    for (const handler of activityHandlers) handler({ runId, storyId: "s1" });
  });
}

describe("Mesa: intento que se muestra", () => {
  it("prefiere el intento en marcha; si no, el último terminado", () => {
    const done1 = summary({ id: "r1", number: 1, state: "completed" });
    const done2 = summary({ id: "r2", number: 2, state: "failed" });
    const live = summary({ id: "r3", number: 3, state: "waiting_approval" });
    expect(pickTableRun([done2, live, done1])?.id).toBe("r3");
    expect(pickTableRun([done1, done2])?.id).toBe("r2");
    expect(pickTableRun([])).toBeNull();
  });
});

describe("Mesa: intento en marcha", () => {
  it("sienta al coordinador y a los subagentes con nombre y estado en texto", async () => {
    setup({ participants: ACTIVE_SCENE });
    const list = await screen.findByRole("list", {
      name: "Participantes del intento #1",
    });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(5);
    expect(
      screen.getByRole("heading", { name: "Intento #1 · En ejecución" }),
    ).toBeVisible();
    expect(screen.queryByText(/nadie trabaja ahora/)).toBeNull();
    expect(mocked.getRunParticipants).toHaveBeenCalledWith("p1", "r1");

    // Coordinador: el agente del intento, con su nombre actual del Equipo.
    expect(within(seat(items, 0)).getByText("Ada (A-1)")).toBeVisible();
    expect(within(seat(items, 0)).getByText("Coordinador")).toBeVisible();
    expect(within(seat(items, 0)).getByText("Trabajando")).toBeVisible();

    // Subagente que el núcleo asoció a un agente del Equipo.
    expect(within(seat(items, 1)).getByText("Beto (A-2)")).toBeVisible();
    expect(within(seat(items, 1)).getByText("Subagente 1")).toBeVisible();
    expect(within(seat(items, 1)).queryByTestId("generic-figure")).toBeNull();

    // Genérico: aunque declare el nombre de un agente, no toma su identidad ni su avatar.
    expect(within(seat(items, 2)).getByText("Subagente 2")).toBeVisible();
    expect(
      within(seat(items, 2)).getByText("Genérico · tipo declarado: Ada"),
    ).toBeVisible();
    expect(within(seat(items, 2)).queryByText(/A-1/)).toBeNull();
    expect(within(seat(items, 2)).getByTestId("generic-figure")).toBeVisible();
    expect(
      within(seat(items, 2)).getByText("Esperando permiso", {
        selector: ".badge",
      }),
    ).toBeVisible();

    expect(within(seat(items, 3)).getByText("Terminado")).toBeVisible();
    expect(within(seat(items, 4)).getByText("Genérico")).toBeVisible();
  });

  it("globos: «…» en quien trabaja, «!» en quien espera permiso, ninguno en el terminado", async () => {
    setup({ participants: ACTIVE_SCENE });
    const items = within(
      await screen.findByRole("list", { name: /Participantes/ }),
    ).getAllByRole("listitem");

    const working = within(seat(items, 0)).getByRole("button", {
      name: "Pensamiento de Ada (A-1): trabajando",
    });
    expect(working.querySelectorAll(".thought__dot")).toHaveLength(3);
    const waiting = within(seat(items, 2)).getByRole("button", {
      name: "Pensamiento de Subagente 2: esperando permiso",
    });
    expect(waiting).toHaveTextContent("!");
    expect(
      within(seat(items, 3)).queryByRole("button", { name: /Pensamiento/ }),
    ).toBeNull();
    expect(
      screen.getAllByRole("button", { name: /Pensamiento de/ }),
    ).toHaveLength(4);

    // Sin abrir nada, la actividad ya es la descripción accesible de cada globo.
    expect(working).toHaveAccessibleDescription(
      /^Ada \(A-1\) · Trabajando\s?pensamiento:\s?Reparto el trabajo$/,
    );
    expect(waiting).toHaveAccessibleDescription(
      /^Subagente 2 · Esperando permiso\s?herramienta:\s?Write nota\.md$/,
    );
    expect(
      within(seat(items, 4)).getByRole("button", { name: /Pensamiento/ }),
    ).toHaveAccessibleDescription(
      /^Subagente 4 · Trabajando\s?Sin actividad reportada ahora$/,
    );
  });

  it("el foco despliega la actividad como texto plano y Escape la cierra", async () => {
    const user = userEvent.setup();
    const { container } = setup({ participants: ACTIVE_SCENE });
    const items = within(
      await screen.findByRole("list", { name: /Participantes/ }),
    ).getAllByRole("listitem");
    const tooltip = within(seat(items, 1)).getByRole("tooltip", {
      hidden: true,
    });
    expect(tooltip).not.toBeVisible();

    // Orden de tabulación: primero el globo del coordinador, después el del subagente 1.
    await user.tab();
    expect(
      screen.getByRole("button", { name: /Pensamiento de Ada/ }),
    ).toHaveFocus();
    expect(screen.getByText("Reparto el trabajo")).toBeVisible();
    await user.tab();
    expect(
      screen.getByRole("button", { name: "Ver conversación de Ada (A-1)" }),
    ).toHaveFocus();
    await user.tab();
    const bubble = within(seat(items, 1)).getByRole("button", {
      name: /Pensamiento/,
    });
    expect(bubble).toHaveFocus();
    expect(screen.getByText("Reparto el trabajo")).not.toBeVisible();

    expect(tooltip).toBeVisible();
    expect(within(tooltip).getByText("Read <b>x</b>")).toBeVisible();
    expect(within(tooltip).getByText(/herramienta/)).toBeVisible();
    expect(container.querySelector("b")).toBeNull();

    await user.keyboard("{Escape}");
    expect(tooltip).not.toBeVisible();
    expect(bubble).toHaveFocus();
    // Un clic lo vuelve a abrir; salir con Tab lo cierra.
    await user.click(bubble);
    expect(tooltip).toBeVisible();
    await user.tab();
    expect(tooltip).not.toBeVisible();
  });

  it("el ratón despliega y repliega el globo", async () => {
    const user = userEvent.setup();
    setup({ participants: ACTIVE_SCENE });
    const bubble = await screen.findByRole("button", {
      name: /Pensamiento de Ada/,
    });
    await user.hover(bubble);
    expect(screen.getByText("Reparto el trabajo")).toBeVisible();
    await user.unhover(bubble);
    expect(screen.getByText("Reparto el trabajo")).not.toBeVisible();
  });

  it("sin participantes todavía: solo el texto, sin personajes ni globos", async () => {
    setup({ runs: [summary({ state: "preparing" })], participants: [] });
    expect(
      await screen.findByText("El agente todavía no ha empezado su turno."),
    ).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
  });

  it("coordinador que ya no está en el Equipo: su nombre, sin el avatar de nadie", async () => {
    setup({
      runs: [summary({ agentId: "borrado", agentNumber: 9 })],
      participants: [participant(0)],
    });
    const item = await screen.findByRole("listitem");
    expect(within(item).getByText("Nombre del intento (A-9)")).toBeVisible();
    expect(within(item).getByTestId("generic-figure")).toBeVisible();
  });

  it("un aviso run-activity del intento provoca una sola relectura agrupada", async () => {
    setup({ participants: [participant(0)] });
    await screen.findByRole("listitem");
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);

    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0, { activity: "Ahora leo", activityKind: "message" }),
      ],
      overflow: false,
    });
    act(() => {
      for (const handler of activityHandlers) {
        handler({ runId: "otro", storyId: "s1" });
        handler({ runId: "r1", storyId: "s1" });
        handler({ runId: "r1", storyId: "s1" });
        handler({ runId: "r1", storyId: "s1" });
      }
    });
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: /Pensamiento de Ada/ }),
      ).toHaveAccessibleDescription(/mensaje:\s?Ahora leo$/);
    });
  });

  it("un aviso run-change de la historia relee los intentos; el de otra, no", async () => {
    setup({ participants: [participant(0)] });
    await screen.findByRole("listitem");
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(1);

    act(() => {
      for (const handler of changeHandlers)
        handler({ runIds: ["x"], storyIds: ["otra"] });
    });
    await sleep(RUN_CHANGE_BATCH_MS + 50);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(1);

    mocked.listStoryRuns.mockResolvedValue([
      summary({ state: "completed", lastSequence: 4 }),
    ]);
    act(() => {
      for (const handler of changeHandlers)
        handler({ runIds: ["r1"], storyIds: ["s1"] });
    });
    await sleep(RUN_CHANGE_BATCH_MS + 50);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(2);
    expect(
      await screen.findByText(
        "Último intento, terminado: nadie trabaja ahora.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
  });

  it("al desmontar deja de escuchar los avisos", async () => {
    const view = setup({ participants: [participant(0)] });
    await screen.findByRole("listitem");
    expect(activityHandlers.size).toBe(1);
    expect(changeHandlers.size).toBe(1);
    view.unmount();
    expect(activityHandlers.size).toBe(0);
    expect(changeHandlers.size).toBe(0);
  });
});

describe("Mesa: sin intento en marcha", () => {
  it("último intento terminado: personajes como «Terminado», sin globos", async () => {
    setup({
      runs: [
        summary({ id: "r1", number: 1, state: "completed" }),
        summary({ id: "r2", number: 2, state: "interrupted" }),
      ],
      // La última foto de un intento interrumpido puede decir que aún trabajaban.
      participants: [
        participant(0, { activity: "A medias", activityKind: "tool" }),
        participant(1, { agentId: "a2", state: "waiting_permission" }),
      ],
    });
    const items = await screen.findAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(mocked.getRunParticipants).toHaveBeenCalledWith("p1", "r2");
    expect(
      screen.getByRole("heading", { name: "Intento #2 · Interrumpido" }),
    ).toBeVisible();
    expect(
      screen.getByText("Último intento, terminado: nadie trabaja ahora."),
    ).toBeVisible();
    expect(screen.getAllByText("Terminado")).toHaveLength(2);
    expect(screen.queryByText("Trabajando")).toBeNull();
    expect(screen.queryByText("Esperando permiso")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
    expect(screen.queryByText("A medias")).toBeNull();
  });

  it("terminado sin datos de participantes: texto neutro, sin personajes", async () => {
    setup({ runs: [summary({ state: "failed" })], participants: [] });
    expect(
      await screen.findByText(/Sin datos de participantes de este intento/),
    ).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("proceso de prueba: su rótulo y ningún personaje ni pensamiento", async () => {
    setup({
      executor: { kind: "testProcess", scenario: "slow" },
      // Aunque llegaran participantes, un proceso de prueba no sienta a nadie.
      participants: [participant(0)],
    });
    expect(await screen.findByText("Proceso de prueba (sin IA)")).toBeVisible();
    expect(screen.getByText(/no hay agentes en la mesa/)).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
  });

  it("intento en cola: nadie trabaja todavía", async () => {
    setup({
      runs: [summary({ state: "queued" })],
      executor: null,
      // Aunque llegara una foto con participantes, en cola no se sienta a nadie.
      participants: [participant(0)],
    });
    expect(
      await screen.findByText(
        "El intento está en cola: nadie trabaja todavía.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
  });

  it("sin intentos: estado vacío que remite a la pestaña «Historia»", async () => {
    setup({ runs: [] });
    expect(
      await screen.findByText(/todavía no tiene intentos.*pestaña «Historia»/),
    ).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(mocked.getRun).not.toHaveBeenCalled();
    expect(mocked.getRunParticipants).not.toHaveBeenCalled();
  });

  it("si no se pueden leer los intentos, lo dice y permite reintentar", async () => {
    const user = userEvent.setup();
    mocked.listActiveClaims.mockResolvedValue([]);
    mocked.listStoryRuns.mockRejectedValueOnce(new Error("fallo"));
    mocked.listStoryRuns.mockResolvedValue([]);
    render(<StoryTable projectId="p1" storyId="s1" visible />);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudieron leer los intentos/,
    );
    await user.click(screen.getByRole("button", { name: "Reintentar" }));
    expect(await screen.findByText(/todavía no tiene intentos/)).toBeVisible();
  });
});

describe("Mesa: reclamo por MCP", () => {
  it("el agente externo aparece como «reportado», sin globo ni estado de trabajo", async () => {
    setup({ runs: [], claims: [claim("a4"), claim("a2", "otra-historia")] });
    const outside = await screen.findByRole("list", {
      name: "Agentes con reclamo",
    });
    const items = within(outside).getAllByRole("listitem");
    expect(items).toHaveLength(1);
    expect(within(seat(items, 0)).getByText("Dora (A-4)")).toBeVisible();
    expect(
      within(seat(items, 0)).getByText("Reclamada por MCP (reportado)"),
    ).toBeVisible();
    expect(
      screen.getByRole("heading", { name: "Fuera de la mesa" }),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
    expect(screen.queryByText("Trabajando")).toBeNull();
  });

  it("junto a un intento en marcha de otro agente se muestra aparte", async () => {
    setup({ participants: [participant(0)], claims: [claim("a4")] });
    const outside = await screen.findByRole("list", {
      name: "Agentes con reclamo",
    });
    expect(within(outside).getByText("Dora (A-4)")).toBeVisible();
    // Los reclamos pueden llegar antes que los participantes: se espera a los dos.
    const seats = await screen.findByRole("list", { name: /Participantes/ });
    expect(within(seats).getAllByRole("listitem")).toHaveLength(1);
  });

  it("no se duplica si ya es el coordinador del intento en marcha", async () => {
    setup({ participants: [participant(0)], claims: [claim("a1")] });
    await screen.findByRole("list", { name: /Participantes/ });
    await waitFor(() => {
      expect(mocked.listActiveClaims).toHaveBeenCalled();
    });
    await sleep(0);
    expect(
      screen.queryByRole("list", { name: "Agentes con reclamo" }),
    ).toBeNull();
    expect(screen.queryByText(/Reclamada por MCP/)).toBeNull();
    expect(screen.getAllByText("Ada (A-1)")).toHaveLength(1);
  });

  it("un reclamo vencido no se muestra", async () => {
    setup({
      runs: [],
      claims: [{ ...claim("a4"), expiresAt: "2020-01-01T00:00:00Z" }],
    });
    await screen.findByText(/todavía no tiene intentos/);
    await sleep(0);
    expect(screen.queryByText(/Reclamada por MCP/)).toBeNull();
  });
});

describe("Mesa: nunca afirma más de lo que sabe", () => {
  it("preparando con una foto que dice «trabajando»: sin personajes ni globos", async () => {
    setup({
      runs: [summary({ state: "preparing" })],
      participants: [
        participant(0, { activity: "Leo", activityKind: "tool" }),
        participant(1, { state: "waiting_permission" }),
      ],
    });
    expect(
      await screen.findByText("El agente todavía no ha empezado su turno."),
    ).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
    expect(screen.queryByText("Trabajando")).toBeNull();
    expect(screen.queryByText("Leo")).toBeNull();
  });

  it("al cambiar de intento no queda ningún asiento del anterior mientras carga el nuevo", async () => {
    const r1 = summary({ id: "r1", number: 1, state: "completed" });
    const r2 = summary({ id: "r2", number: 2, state: "running" });
    setup({ runs: [r1], participants: [participant(0), participant(1)] });
    expect(await screen.findAllByRole("listitem")).toHaveLength(2);

    mocked.listStoryRuns.mockResolvedValue([r1, r2]);
    mocked.getRun.mockImplementation((_project, runId) =>
      Promise.resolve(detail(runId === "r2" ? r2 : r1, { kind: "claudeAcp" })),
    );
    // Los participantes del intento nuevo no llegan todavía.
    mocked.getRunParticipants.mockImplementation((_project, runId) =>
      runId === "r2"
        ? new Promise(() => undefined)
        : Promise.resolve({ participants: [participant(0)], overflow: false }),
    );
    emitRunChange({ runIds: ["r2"], storyIds: ["s1"] });
    await sleep(RUN_CHANGE_BATCH_MS + 50);

    expect(
      await screen.findByRole("heading", { name: "Intento #2 · En ejecución" }),
    ).toBeVisible();
    expect(screen.getByText("Cargando participantes…")).toBeVisible();
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.queryByText(/nadie trabaja ahora/)).toBeNull();
    expect(mocked.getRunParticipants).toHaveBeenLastCalledWith("p1", "r2");
  });

  it("con un detalle anterior al estado del intento no dice nada del agente ni del proceso de prueba", async () => {
    const queued = summary({ state: "queued", lastSequence: 1 });
    setup({ runs: [queued], executor: null, participants: [] });
    await screen.findByText("El intento está en cola: nadie trabaja todavía.");

    // El intento ya corre, pero el detalle nuevo (con su ejecutor) aún no ha llegado.
    const running = summary({ state: "running", lastSequence: 4 });
    mocked.listStoryRuns.mockResolvedValue([running]);
    let deliver: (value: RunDetail) => void = () => undefined;
    mocked.getRun.mockImplementation(
      () =>
        new Promise<RunDetail>((resolve) => {
          deliver = resolve;
        }),
    );
    emitRunChange({ runIds: ["r1"], storyIds: ["s1"] });
    await sleep(RUN_CHANGE_BATCH_MS + 50);

    expect(
      await screen.findByRole("heading", { name: "Intento #1 · En ejecución" }),
    ).toBeVisible();
    expect(screen.getByText("Cargando participantes…")).toBeVisible();
    expect(
      screen.queryByText("El agente todavía no ha empezado su turno."),
    ).toBeNull();
    expect(screen.queryByText(/en cola/)).toBeNull();

    act(() => {
      deliver(detail(running, { kind: "testProcess", scenario: "success" }));
    });
    expect(await screen.findByText("Proceso de prueba (sin IA)")).toBeVisible();
  });

  it("reclamo del mismo agente con el intento en marcha aún sin asientos: se ve fuera de la mesa", async () => {
    setup({ participants: [], claims: [claim("a1")] });
    expect(
      await screen.findByText("El agente todavía no ha empezado su turno."),
    ).toBeVisible();
    const outside = await screen.findByRole("list", {
      name: "Agentes con reclamo",
    });
    expect(within(outside).getByText("Ada (A-1)")).toBeVisible();
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
  });

  it("avisa cuando hay más subagentes de los que se distinguen", async () => {
    setup({ participants: [participant(0)], overflow: true });
    expect(
      await screen.findByText(/más subagentes de los que se distinguen/),
    ).toBeVisible();
  });

  it("no usa estilos en línea (CSP), tampoco con un globo desplegado", async () => {
    const user = userEvent.setup();
    const { container } = setup({
      participants: ACTIVE_SCENE,
      claims: [claim("a4")],
    });
    await user.hover(
      await screen.findByRole("button", { name: /Pensamiento de Ada/ }),
    );
    await screen.findByRole("list", { name: "Agentes con reclamo" });
    expect(container.querySelector("[style]")).toBeNull();
    expect(
      within(screen.getByRole("list", { name: /Participantes/ })).getAllByRole(
        "listitem",
      ),
    ).toHaveLength(5);
  });
});

describe("Mesa: globo, foco y teclado", () => {
  it("el desplegado dice de quién es y su estado", async () => {
    const user = userEvent.setup();
    setup({ participants: ACTIVE_SCENE });
    const bubble = await screen.findByRole("button", {
      name: /Pensamiento de Beto/,
    });
    await user.hover(bubble);
    expect(screen.getByText("Beto (A-2) · Trabajando")).toBeVisible();
  });

  it("Escape cierra también el globo abierto con el ratón", async () => {
    const user = userEvent.setup();
    setup({ participants: ACTIVE_SCENE });
    const bubble = await screen.findByRole("button", {
      name: /Pensamiento de Ada/,
    });
    await user.hover(bubble);
    expect(screen.getByText("Reparto el trabajo")).toBeVisible();
    expect(bubble).not.toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.getByText("Reparto el trabajo")).not.toBeVisible();
  });

  it("si el globo enfocado desaparece, el foco se queda en su asiento", async () => {
    const user = userEvent.setup();
    setup({
      participants: [participant(0), participant(1, { agentId: "a2" })],
    });
    const items = within(
      await screen.findByRole("list", { name: /Participantes/ }),
    ).getAllByRole("listitem");
    await user.tab();
    await user.tab();
    await user.tab();
    expect(
      within(seat(items, 1)).getByRole("button", { name: /Pensamiento/ }),
    ).toHaveFocus();

    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0),
        participant(1, { agentId: "a2", state: "finished", endedAtMs: 9 }),
      ],
      overflow: false,
    });
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    await waitFor(() => {
      expect(
        within(seat(items, 1)).queryByRole("button", { name: /Pensamiento/ }),
      ).toBeNull();
    });
    expect(within(seat(items, 1)).getByText("Terminado")).toBeVisible();
    expect(seat(items, 1)).toHaveFocus();
    expect(document.body).not.toHaveFocus();
  });

  it("al terminar el intento, el foco del globo queda en el asiento", async () => {
    const user = userEvent.setup();
    setup({ participants: [participant(0)] });
    const item = await screen.findByRole("listitem");
    await user.tab();
    expect(
      within(item).getByRole("button", { name: /Pensamiento/ }),
    ).toHaveFocus();

    mocked.listStoryRuns.mockResolvedValue([
      summary({ state: "completed", lastSequence: 4 }),
    ]);
    emitRunChange({ runIds: ["r1"], storyIds: ["s1"] });
    await sleep(RUN_CHANGE_BATCH_MS + 50);
    await screen.findByText("Último intento, terminado: nadie trabaja ahora.");
    expect(screen.queryByRole("button", { name: /Pensamiento/ })).toBeNull();
    expect(screen.getByRole("listitem")).toHaveFocus();
  });
});

describe("Mesa: relecturas", () => {
  it("mientras corre se relee por intervalo; oculta, no", async () => {
    vi.useFakeTimers();
    const view = setup({ participants: [participant(0)] });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(2);

    view.rerender(<StoryTable projectId="p1" storyId="s1" visible={false} />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS * 3);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(2);

    // Al desmontar no queda ningún temporizador.
    view.rerender(<StoryTable projectId="p1" storyId="s1" visible />);
    view.unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS * 2);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
  });

  it("un intento terminado no se relee por intervalo", async () => {
    vi.useFakeTimers();
    setup({
      runs: [summary({ state: "completed" })],
      participants: [participant(0)],
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS * 2);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(1);
  });

  it("oculta, un aviso run-activity no relee; al volver se relee todo", async () => {
    const view = setup({ participants: [participant(0)], visible: false });
    await waitFor(() => {
      expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);
    });
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);

    view.rerender(
      <StoryTable projectId="p1" storyId="s1" visible refreshSignal={1} />,
    );
    await waitFor(() => {
      expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
    });
    expect(mocked.listStoryRuns).toHaveBeenCalledTimes(2);
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(2);
  });

  it("si una relectura de los intentos falla, conserva la escena y permite reintentar", async () => {
    const user = userEvent.setup();
    setup({ participants: [participant(0)] });
    await screen.findByRole("listitem");

    mocked.listStoryRuns.mockRejectedValueOnce(new Error("fallo"));
    emitRunChange({ runIds: ["r1"], storyIds: ["s1"] });
    await sleep(RUN_CHANGE_BATCH_MS + 50);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudieron leer los intentos.*lo último que se leyó/,
    );
    expect(screen.getByRole("listitem")).toBeVisible();
    expect(screen.getByText("Ada (A-1)")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Reintentar" }));
    await waitFor(() => {
      expect(screen.queryByRole("alert")).toBeNull();
    });
    expect(screen.getByRole("listitem")).toBeVisible();
  });
});

describe("Mesa: Equipo y reclamos que no se pueden leer", () => {
  it("sin el Equipo no dice que un agente «no está disponible»; con error permite reintentar", async () => {
    const user = userEvent.setup();
    mocked.listAgents.mockRejectedValueOnce(new Error("fallo"));
    setup({
      participants: [participant(0), participant(1, { agentId: "a2" })],
    });
    const items = await screen.findAllByRole("listitem");
    expect(
      within(seat(items, 0)).getByText("Nombre del intento (A-1)"),
    ).toBeVisible();
    expect(within(seat(items, 1)).getByText("Agente del Equipo")).toBeVisible();
    expect(screen.queryByText(/Equipo no disponible/)).toBeNull();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudo leer el Equipo/,
    );

    await user.click(
      screen.getByRole("button", { name: "Reintentar leer el Equipo" }),
    );
    expect(await screen.findByText("Beto (A-2)")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("mientras el Equipo carga, el subagente asociado lleva un rótulo neutro", async () => {
    mocked.listAgents.mockReturnValue(new Promise(() => undefined));
    setup({
      participants: [participant(0), participant(1, { agentId: "a2" })],
    });
    const items = await screen.findAllByRole("listitem");
    expect(within(seat(items, 1)).getByText("Agente del Equipo")).toBeVisible();
    expect(screen.queryByText(/Equipo no disponible/)).toBeNull();
  });

  it("con el Equipo leído, un agente que ya no está figura como no disponible", async () => {
    setup({
      participants: [participant(0), participant(1, { agentId: "borrado" })],
    });
    expect(
      await screen.findByText("Agente del Equipo no disponible"),
    ).toBeVisible();
  });

  it("el error de los reclamos se anuncia y permite reintentar", async () => {
    const user = userEvent.setup();
    mocked.listActiveClaims.mockRejectedValueOnce(new Error("fallo"));
    setup({ runs: [], claims: [claim("a4")] });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudieron leer los reclamos por MCP/,
    );
    expect(screen.queryByText(/Reclamada por MCP/)).toBeNull();

    await user.click(
      screen.getByRole("button", { name: "Reintentar leer los reclamos" }),
    );
    expect(await screen.findByText("Dora (A-4)")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("Mesa: coste estimado del intento (HU-038)", () => {
  it("sin informar es «no disponible», nunca 0; sin tope lo dice", async () => {
    setup({ participants: [participant(0)] });
    expect(
      await screen.findByText("Coste estimado: no disponible (sin tope)"),
    ).toBeVisible();
  });

  it("muestra el coste informado frente al tope del intento", async () => {
    setup({
      runs: [
        summary({
          state: "completed",
          costLimitUsdMicros: 2_500_000,
          usage: {
            inputTokens: 1,
            outputTokens: 2,
            cachedInputTokens: null,
            costUsdMicros: 420_000,
          },
        }),
      ],
      participants: [participant(0)],
    });
    expect(
      await screen.findByText(/^Coste estimado: 0,42 USD de 2,50 USD$/),
    ).toBeVisible();
  });
});

describe("Mesa: Codex con modelo local (HU-037)", () => {
  it("sienta a sus participantes como con cualquier otro agente", async () => {
    setup({
      executor: { kind: "codexLocal" },
      participants: [
        participant(0, { activity: "Leo el README", activityKind: "tool" }),
      ],
    });
    const item = await screen.findByRole("listitem");
    expect(within(item).getByText("Ada (A-1)")).toBeVisible();
    expect(within(item).getByText("Trabajando")).toBeVisible();
    expect(
      within(item).getByRole("button", { name: /Pensamiento de Ada/ }),
    ).toBeVisible();
    expect(
      within(item).getByRole("button", {
        name: "Ver conversación de Ada (A-1)",
      }),
    ).toBeVisible();
    expect(screen.queryByText(/Proceso de prueba/)).toBeNull();
  });
});

describe("Mesa: indicaciones al coordinador (HU-048)", () => {
  const waitingRun = (overrides: Partial<RunSummary> = {}) =>
    summary({
      state: "waiting_instruction",
      waitingInstructionSince: "2026-12-05T10:00:00Z",
      turn: 2,
      ...overrides,
    });
  const WAITING_SCENE = [
    participant(0, { state: "waiting_instruction" }),
    participant(1, { state: "finished", endedAtMs: 9 }),
  ];
  const instruction = (
    fields: Partial<RunInstruction> = {},
  ): RunInstruction => ({
    id: "i1",
    runId: "r1",
    number: 1,
    text: "Sigue con las pruebas",
    createdAt: "2026-12-05T10:01:00Z",
    deliveredAt: null,
    ...fields,
  });
  const box = () => screen.findByLabelText("Indicación para el coordinador");

  it("en espera: el coordinador espera sin globo ni animación, con el turno y el cuadro habilitado", async () => {
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    expect(
      await screen.findByRole("heading", {
        name: "Intento #1 · Esperando tu indicación",
      }),
    ).toBeVisible();
    expect(await screen.findByText("Turno 2")).toBeVisible();
    const items = within(
      await screen.findByRole("list", {
        name: "Participantes del intento #1",
      }),
    ).getAllByRole("listitem");
    const head = seat(items, 0);
    expect(within(head).getByText("Esperando tu indicación")).toBeVisible();
    expect(head).toHaveClass("mesa__seat--waiting_instruction");
    expect(head).not.toHaveClass("mesa__seat--working");
    // Nadie trabaja: ningún globo de pensamiento en toda la mesa.
    expect(screen.queryByRole("button", { name: /Pensamiento de/ })).toBeNull();
    expect(screen.queryByRole("tooltip")).toBeNull();

    const text = await box();
    expect(text).not.toHaveAttribute("readonly");
    expect(text).not.toHaveAttribute("aria-disabled");
    expect(text).toHaveAccessibleDescription(
      /La sesión se cierra sola tras 10 minutos sin indicaciones\. Terminar la sesión no acepta la historia\./,
    );
    expect(text).toHaveAccessibleDescription(/0 de 4\s000 caracteres/);
    expect(screen.getByRole("button", { name: "Enviar" })).toBeEnabled();
    expect(
      screen.getByRole("button", { name: "Terminar sesión" }),
    ).toBeEnabled();
  });

  it("en espera nadie figura trabajando aunque la última foto diga otra cosa", async () => {
    setup({
      runs: [waitingRun()],
      participants: [
        participant(0, { activity: "Leo", activityKind: "tool" }),
        participant(1, { activity: "Busco", activityKind: "tool" }),
      ],
    });
    const items = within(
      await screen.findByRole("list", {
        name: "Participantes del intento #1",
      }),
    ).getAllByRole("listitem");
    expect(
      within(seat(items, 0)).getByText("Esperando tu indicación"),
    ).toBeVisible();
    expect(within(seat(items, 1)).getByText("Terminado")).toBeVisible();
    expect(screen.queryByText("Trabajando")).toBeNull();
    expect(screen.queryByRole("button", { name: /Pensamiento de/ })).toBeNull();
  });

  it("sin poder leer la configuración no dice ningún número de minutos", async () => {
    mocked.getRunSettings.mockRejectedValue(new Error("sin almacén"));
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });
    const text = await box();
    await waitFor(() => {
      expect(text).toHaveAccessibleDescription(
        /La sesión se cierra sola tras un tiempo sin indicaciones\./,
      );
    });
    expect(text).not.toHaveAccessibleDescription(/minutos? sin indicaciones/);
  });

  it("enviar manda el texto recortado con proyecto, intento y requestId; después vacía, anuncia y devuelve el foco", async () => {
    const user = userEvent.setup();
    mocked.sendRunInstruction.mockResolvedValue(instruction({ number: 3 }));
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    const text = await box();
    await user.type(text, "  Añade **pruebas**\ny revisa el README  ");
    expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(true);
    const reads = mocked.listStoryRuns.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Enviar" }));

    expect(mocked.sendRunInstruction).toHaveBeenCalledTimes(1);
    expect(mocked.sendRunInstruction).toHaveBeenCalledWith({
      requestId: expect.stringMatching(/\S/) as string,
      projectId: "p1",
      runId: "r1",
      text: "Añade **pruebas**\ny revisa el README",
    });
    expect(await screen.findByText("Indicación enviada (#3).")).toBeVisible();
    expect(text).toHaveValue("");
    expect(text).toHaveFocus();
    await waitFor(() => {
      expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(false);
    });
    // Se relee el intento.
    await waitFor(() => {
      expect(mocked.listStoryRuns.mock.calls.length).toBeGreaterThan(reads);
    });

    // Otro envío estrena `requestId`.
    await user.type(text, "Otra");
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    const [first, second] = mocked.sendRunInstruction.mock.calls;
    expect(second?.[0].requestId).not.toBe(first?.[0].requestId);
  });

  it("⌘+Intro y Ctrl+Intro envían; Intro solo añade una línea", async () => {
    const user = userEvent.setup();
    mocked.sendRunInstruction.mockResolvedValue(instruction());
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    const text = await box();
    await user.type(text, "Uno{Enter}dos");
    expect(text).toHaveValue("Uno\ndos");
    expect(mocked.sendRunInstruction).not.toHaveBeenCalled();

    await user.keyboard("{Meta>}{Enter}{/Meta}");
    await waitFor(() => {
      expect(mocked.sendRunInstruction).toHaveBeenCalledWith(
        expect.objectContaining({ text: "Uno\ndos" }),
      );
    });
    await waitFor(() => {
      expect(text).toHaveValue("");
    });
    await user.type(text, "Tres");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await waitFor(() => {
      expect(mocked.sendRunInstruction).toHaveBeenCalledTimes(2);
    });
  });

  it("con un error conserva el borrador y repite con el mismo requestId", async () => {
    const user = userEvent.setup();
    mocked.sendRunInstruction
      .mockRejectedValueOnce({
        code: "internal",
        message: "La base está ocupada.",
        recoverable: true,
      } satisfies ErrorPayload)
      .mockResolvedValue(instruction());
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    const text = await box();
    await user.type(text, "Revisa el fallo");
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No se envió la indicación: La base está ocupada.",
    );
    expect(text).toHaveValue("Revisa el fallo");
    expect(screen.queryByText(/Indicación enviada/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Enviar" }));
    await waitFor(() => {
      expect(mocked.sendRunInstruction).toHaveBeenCalledTimes(2);
    });
    const [first, second] = mocked.sendRunInstruction.mock.calls;
    expect(second?.[0].requestId).toBe(first?.[0].requestId);
    expect(await screen.findByText("Indicación enviada (#1).")).toBeVisible();
  });

  it("un error de validación del texto aparece junto al cuadro; vacío o demasiado largo no se envía", async () => {
    const user = userEvent.setup();
    mocked.sendRunInstruction.mockRejectedValue({
      code: "validation",
      field: "text",
      message: "El texto parece contener un secreto.",
      recoverable: true,
    } satisfies ErrorPayload);
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    const text = await box();
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    expect(mocked.sendRunInstruction).not.toHaveBeenCalled();
    expect(text).toHaveAttribute("aria-invalid", "true");
    expect(text).toHaveAccessibleDescription(
      /Escribe la indicación antes de enviarla\./,
    );

    await user.click(text);
    await user.paste("x".repeat(4001));
    expect(text).toHaveAccessibleDescription(/4\s001 de 4\s000 caracteres/);
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    expect(mocked.sendRunInstruction).not.toHaveBeenCalled();
    expect(text).toHaveAccessibleDescription(/como máximo 4\s000 caracteres/);

    await user.clear(text);
    await user.type(text, "clave");
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    await waitFor(() => {
      expect(text).toHaveAccessibleDescription(
        /El texto parece contener un secreto\./,
      );
    });
    expect(text).toHaveValue("clave");
  });

  it("instruction_closed muestra su mensaje, conserva el borrador y relee el intento", async () => {
    const user = userEvent.setup();
    mocked.sendRunInstruction.mockRejectedValue({
      code: "instruction_closed",
      message: "La sesión se cerró por inactividad.",
      recoverable: true,
    } satisfies ErrorPayload);
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });

    const text = await box();
    await user.type(text, "Sigue");
    const reads = mocked.listStoryRuns.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Enviar" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "La sesión se cerró por inactividad.",
    );
    expect(text).toHaveValue("Sigue");
    await waitFor(() => {
      expect(mocked.listStoryRuns.mock.calls.length).toBeGreaterThan(reads);
    });
  });

  it("mientras el agente trabaja el cuadro se ve bloqueado con su explicación", async () => {
    const user = userEvent.setup();
    setup({ participants: [participant(0)] });

    const text = await box();
    expect(text).toHaveAttribute("readonly");
    expect(text).toHaveAttribute("aria-disabled", "true");
    expect(text).toHaveAccessibleDescription(
      /Podrás escribirle cuando termine su turno\./,
    );
    expect(screen.getByRole("button", { name: "Enviar" })).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "Terminar sesión" }),
    ).toBeDisabled();
    await user.type(text, "hola");
    await user.keyboard("{Meta>}{Enter}{/Meta}");
    expect(text).toHaveValue("");
    expect(mocked.sendRunInstruction).not.toHaveBeenCalled();
  });

  it("el proceso de prueba, la cola y los intentos terminados no tienen cuadro de indicaciones", async () => {
    const { unmount } = setup({
      executor: { kind: "testProcess", scenario: "slow" },
    });
    expect(
      await screen.findByText(/proceso de\s+prueba: no hay/),
    ).toBeVisible();
    expect(
      screen.queryByLabelText("Indicación para el coordinador"),
    ).toBeNull();
    unmount();

    setup({
      runs: [summary({ state: "completed", endedAt: "2026-12-05T10:00:00Z" })],
      participants: [participant(0, { state: "finished" })],
    });
    expect(await screen.findByText("Terminado")).toBeVisible();
    expect(
      screen.queryByLabelText("Indicación para el coordinador"),
    ).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Terminar sesión" }),
    ).toBeNull();
  });

  it("con una indicación enviada sin entregar no admite otra", async () => {
    setup({
      runs: [waitingRun()],
      participants: WAITING_SCENE,
      instructions: [
        instruction({ number: 1, deliveredAt: "2026-12-05T10:01:01Z" }),
        instruction({ id: "i2", number: 2 }),
      ],
    });
    const text = await box();
    await waitFor(() => {
      expect(text).toHaveAccessibleDescription(
        /La indicación #2 está enviada: el agente aún no la ha recibido\./,
      );
    });
    expect(text).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Enviar" })).toBeDisabled();
  });

  it("«Terminar sesión» pide confirmación en línea y llama a endRunSession", async () => {
    const user = userEvent.setup();
    mocked.endRunSession.mockResolvedValue(
      waitingRun({ endRequestedAt: "2026-12-05T10:05:00Z" }),
    );
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });
    await box();

    await user.click(screen.getByRole("button", { name: "Terminar sesión" }));
    expect(mocked.endRunSession).not.toHaveBeenCalled();
    const confirm = screen.getByRole("group", { name: "Terminar sesión" });
    expect(confirm).toHaveTextContent(
      "¿Terminar la sesión del intento #1? El agente se cierra y el intento queda «Completado». No acepta la historia.",
    );
    // Sin diálogo modal; el foco va a la opción que no cambia nada.
    expect(screen.queryByRole("dialog")).toBeNull();
    const keep = within(confirm).getByRole("button", { name: "No, seguir" });
    expect(keep).toHaveFocus();

    await user.click(keep);
    expect(screen.queryByRole("group", { name: "Terminar sesión" })).toBeNull();
    expect(mocked.endRunSession).not.toHaveBeenCalled();
    const trigger = screen.getByRole("button", { name: "Terminar sesión" });
    expect(trigger).toHaveFocus();

    await user.click(trigger);
    const reads = mocked.listStoryRuns.mock.calls.length;
    await user.click(
      screen.getByRole("button", { name: "Sí, terminar sesión" }),
    );
    expect(mocked.endRunSession).toHaveBeenCalledWith({
      requestId: expect.stringMatching(/\S/) as string,
      projectId: "p1",
      runId: "r1",
    });
    await waitFor(() => {
      expect(mocked.listStoryRuns.mock.calls.length).toBeGreaterThan(reads);
    });
    expect(screen.queryByRole("group", { name: "Terminar sesión" })).toBeNull();
  });

  it("si terminar la sesión falla, lo dice y conserva la confirmación", async () => {
    const user = userEvent.setup();
    mocked.endRunSession.mockRejectedValue({
      code: "instruction_closed",
      message: "El agente ya está en otro turno.",
      recoverable: true,
    } satisfies ErrorPayload);
    setup({ runs: [waitingRun()], participants: WAITING_SCENE });
    await box();
    await user.click(screen.getByRole("button", { name: "Terminar sesión" }));
    await user.click(
      screen.getByRole("button", { name: "Sí, terminar sesión" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No se terminó la sesión: El agente ya está en otro turno.",
    );
  });

  it("con el fin de la sesión pedido todo queda bloqueado y lo dice", async () => {
    setup({
      runs: [waitingRun({ endRequestedAt: "2026-12-05T10:05:00Z" })],
      participants: WAITING_SCENE,
    });
    expect(
      await screen.findByRole("heading", {
        name: "Intento #1 · Terminando la sesión",
      }),
    ).toBeVisible();
    const text = await box();
    expect(text).toHaveAttribute("aria-disabled", "true");
    expect(text).toHaveAccessibleDescription(/Terminando la sesión…/);
    expect(screen.getByRole("button", { name: "Enviar" })).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "Terminar sesión" }),
    ).toBeDisabled();
    expect(
      screen
        .getAllByRole("status")
        .some((el) => el.textContent === "Terminando la sesión…"),
    ).toBe(true);
  });

  it("la mesa prefiere la sesión en espera a un intento terminado posterior", () => {
    const waiting = waitingRun({ id: "r1", number: 1 });
    const done = summary({ id: "r2", number: 2, state: "failed" });
    expect(pickTableRun([done, waiting])?.id).toBe("r1");
  });
});

describe("Mesa: empezar a trabajar con tu indicación (HU-049)", () => {
  const ended = (overrides: Partial<RunSummary> = {}) =>
    summary({
      state: "completed",
      endedAt: "2026-12-05T10:00:00Z",
      ...overrides,
    });
  const repo = (id: string, fields: Partial<RepositoryLink> = {}) =>
    ({
      id,
      projectId: "p1",
      path: `/repos/${id}`,
      name: `Repo ${id}`,
      revision: 1,
      createdAt: "2026-12-01T10:00:00Z",
      updatedAt: "2026-12-01T10:00:00Z",
      status: "available",
      ...fields,
    }) satisfies RepositoryLink;
  const settings = (fields: Partial<RunSettings> = {}) =>
    ({
      idleMinutes: 10,
      claudeAcpPath: "/opt/claude-agent-acp",
      codexAcpPath: null,
      localModelBaseUrl: null,
      localModelName: null,
      defaultCostLimitUsdMicros: 2_500_000,
      ...fields,
    }) as RunSettings;
  const started = summary({
    id: "r9",
    number: 9,
    state: "queued",
    startRequestedAt: "2026-12-05T10:00:00Z",
  });
  const toggle = () =>
    screen.findByRole("button", { name: "Empezar a trabajar…" });
  const instructionBox = () =>
    screen.findByLabelText("Tu indicación para el coordinador");
  const submit = () => screen.getByRole("button", { name: "Empezar" });

  beforeEach(() => {
    mocked.getRunSettings.mockResolvedValue(settings());
    mocked.getStoryRelations.mockResolvedValue({
      agent: { id: "a1", number: 1, name: "Ada" },
    } as unknown as StoryRelations);
    mocked.listRepositories.mockResolvedValue([repo("g1")]);
    mocked.getCodexHomeStatus.mockResolvedValue({
      signedIn: false,
    } as never);
    mocked.getApiKeyStatus.mockResolvedValue({ configured: false });
  });

  it("sin intentos: plegado; al desplegarlo, el foco va a la indicación", async () => {
    const user = userEvent.setup();
    setup({ runs: [] });
    const button = await toggle();
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(
      screen.queryByLabelText("Tu indicación para el coordinador"),
    ).toBeNull();
    // Plegado no lee nada del formulario.
    expect(mocked.listRepositories).not.toHaveBeenCalled();
    expect(
      screen.getByText(/arranca con tu indicación junto a la historia/),
    ).toBeVisible();

    await user.click(button);
    expect(button).toHaveAttribute("aria-expanded", "true");
    const text = await instructionBox();
    expect(text).toHaveFocus();
    expect(mocked.startNewRun).not.toHaveBeenCalled();
    // Por defecto, el proceso de prueba (sin IA) y el tope de la configuración.
    expect(
      screen.getByRole("radio", { name: TEST_PROCESS_LABEL }),
    ).toBeChecked();
    await waitFor(() => {
      expect(screen.getByLabelText("Tope de gasto (USD)")).toHaveValue("2,50");
    });
  });

  it.each<RunState>([
    "queued",
    "preparing",
    "running",
    "waiting_approval",
    "waiting_instruction",
  ])("con un intento activo (%s) no se ofrece empezar", async (state) => {
    setup({
      runs: [
        ended({ id: "r0", number: 1 }),
        summary({ id: "r1", number: 2, state }),
      ],
    });
    expect(
      await screen.findByRole("heading", { name: /^Intento #2/ }),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Empezar a trabajar…" }),
    ).toBeNull();
  });

  it("con el último intento terminado sí se ofrece", async () => {
    setup({
      runs: [ended()],
      participants: [participant(0, { state: "finished" })],
    });
    expect(await toggle()).toBeVisible();
  });

  it("con la historia aceptada no se ofrece y lo dice", async () => {
    mocked.listStoryRuns.mockResolvedValue([]);
    mocked.listActiveClaims.mockResolvedValue([]);
    render(
      <StoryTable projectId="p1" storyId="s1" visible closed="accepted" />,
    );
    expect(
      await screen.findByText(
        /La historia está aceptada: no se pueden empezar/,
      ),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Empezar a trabajar…" }),
    ).toBeNull();
  });

  it("llegar con la intención de empezar lo despliega con el foco en la indicación", async () => {
    mocked.listStoryRuns.mockResolvedValue([]);
    mocked.listActiveClaims.mockResolvedValue([]);
    render(<StoryTable projectId="p1" storyId="s1" visible startRequested />);
    const text = await instructionBox();
    await waitFor(() => {
      expect(text).toHaveFocus();
    });
    expect(
      screen.getByRole("button", { name: "Empezar a trabajar…" }),
    ).toHaveAttribute("aria-expanded", "true");
    expect(mocked.startNewRun).not.toHaveBeenCalled();
  });

  it("enviar crea e inicia con todo lo elegido; anuncia, relee y el formulario desaparece", async () => {
    const user = userEvent.setup();
    mocked.startNewRun.mockResolvedValue(started);
    setup({ runs: [] });
    await user.click(await toggle());
    const text = await instructionBox();
    await user.type(text, "  Empieza por el **login**  ");
    expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(true);
    await user.selectOptions(screen.getByLabelText("Agente del intento"), "a2");
    await user.click(screen.getByRole("checkbox", { name: "A-4 Dora" }));
    const limit = screen.getByLabelText("Tope de gasto (USD)");
    await waitFor(() => {
      expect(limit).toHaveValue("2,50");
    });
    await user.clear(limit);
    await user.type(limit, "3");
    await user.click(
      await screen.findByRole("radio", { name: CLAUDE_ACP_LABEL }),
    );
    // Un solo repositorio: se muestra, sin selector.
    expect(await screen.findByText("Repo g1 (/repos/g1)")).toBeVisible();
    expect(screen.queryByLabelText("Repositorio del worktree")).toBeNull();

    // Tras empezar, la lista trae el intento activo.
    mocked.listStoryRuns.mockResolvedValue([started]);
    const reads = mocked.listStoryRuns.mock.calls.length;
    await user.click(submit());

    expect(mocked.startNewRun).toHaveBeenCalledTimes(1);
    expect(mocked.startNewRun).toHaveBeenCalledWith({
      requestId: expect.stringMatching(/\S/) as string,
      projectId: "p1",
      storyId: "s1",
      instruction: "  Empieza por el **login**  ",
      agentId: "a2",
      subagentIds: ["a4"],
      costLimitUsdMicros: 3_000_000,
      executor: { kind: "claudeAcp" },
    });
    expect(
      await screen.findByText(/Intento #9 creado con tu indicación/),
    ).toBeVisible();
    await waitFor(() => {
      expect(mocked.listStoryRuns.mock.calls.length).toBeGreaterThan(reads);
    });
    await waitFor(() => {
      expect(
        screen.queryByRole("button", { name: "Empezar a trabajar…" }),
      ).toBeNull();
    });
    expect(
      await screen.findByRole("heading", { name: /^Intento #9/ }),
    ).toBeVisible();
    expect(
      screen.getByRole("heading", { name: "Mesa", level: 2 }),
    ).toHaveFocus();
    await waitFor(() => {
      expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(false);
    });
  });

  it("indicación vacía: error local sin llamar al núcleo", async () => {
    const user = userEvent.setup();
    setup({ runs: [] });
    await user.click(await toggle());
    const text = await instructionBox();
    await screen.findByText("Repo g1 (/repos/g1)");
    await user.type(text, "   ");
    await user.click(submit());
    expect(mocked.startNewRun).not.toHaveBeenCalled();
    expect(text).toHaveAttribute("aria-invalid", "true");
    expect(text).toHaveAccessibleDescription(
      /Escribe tu indicación para el coordinador\./,
    );
    expect(text).toHaveFocus();
  });

  it("con varios repositorios hay que elegir uno y se envía", async () => {
    const user = userEvent.setup();
    mocked.listRepositories.mockResolvedValue([
      repo("g1"),
      repo("g2"),
      repo("g3", { status: "missing" }),
    ]);
    mocked.startNewRun.mockResolvedValue(started);
    setup({ runs: [] });
    await user.click(await toggle());
    await user.type(await instructionBox(), "Hazlo");
    const select = await screen.findByLabelText("Repositorio del worktree");
    // Solo los disponibles.
    expect(within(select).getAllByRole("option")).toHaveLength(3);
    await waitFor(() => {
      expect(screen.getByLabelText("Tope de gasto (USD)")).toBeEnabled();
    });
    await user.click(submit());
    expect(mocked.startNewRun).not.toHaveBeenCalled();
    expect(select).toHaveAccessibleDescription(
      "Elige el repositorio donde crear el worktree.",
    );

    await user.selectOptions(select, "g2");
    await user.click(submit());
    expect(mocked.startNewRun).toHaveBeenCalledWith(
      expect.objectContaining({
        repositoryId: "g2",
        executor: { kind: "testProcess", scenario: "success" },
        costLimitUsdMicros: 2_500_000,
        instruction: "Hazlo",
      }),
    );
    const input = mocked.startNewRun.mock.calls[0]?.[0];
    expect(input).not.toHaveProperty("agentId");
    expect(input).not.toHaveProperty("subagentIds");
  });

  it("sin repositorios disponibles lo explica y no deja empezar", async () => {
    const user = userEvent.setup();
    mocked.listRepositories.mockResolvedValue([
      repo("g1", { status: "missing" }),
    ]);
    setup({ runs: [] });
    await user.click(await toggle());
    await user.type(await instructionBox(), "Hazlo");
    expect(
      await screen.findByText(/no tiene ningún repositorio vinculado/),
    ).toBeVisible();
    expect(submit()).toBeDisabled();
    expect(submit()).toHaveAccessibleDescription(
      /no tiene ningún repositorio vinculado/,
    );
  });

  it.each([
    ["instruction", "Tu indicación para el coordinador", "Parece un secreto."],
    ["executor", null, "La ejecución no está disponible ahora."],
    ["repositoryId", null, "El repositorio ya no está vinculado."],
  ] as const)(
    "un error de campo %s se muestra en su campo y se reintenta con el mismo requestId",
    async (field, label, message) => {
      const user = userEvent.setup();
      mocked.startNewRun.mockRejectedValue({
        code: "validation",
        field,
        message,
        recoverable: true,
      } satisfies ErrorPayload);
      setup({ runs: [] });
      await user.click(await toggle());
      const text = await instructionBox();
      await user.type(text, "Hazlo");
      await screen.findByText("Repo g1 (/repos/g1)");
      await waitFor(() => {
        expect(screen.getByLabelText("Tope de gasto (USD)")).toBeEnabled();
      });
      await user.click(submit());
      const shown = await screen.findByText(message);
      expect(shown).toHaveAttribute("role", "alert");
      if (label !== null)
        expect(screen.getByLabelText(label)).toHaveAccessibleDescription(
          new RegExp(message.replace(".", "\\.")),
        );
      if (field === "executor")
        expect(
          screen.getByRole("group", { name: "Ejecutor" }),
        ).toHaveAccessibleDescription(message);
      if (field === "repositoryId")
        expect(submit()).toHaveAccessibleDescription(
          new RegExp(message.replace(".", "\\.")),
        );
      // Nada se pierde y nada se anuncia como hecho.
      expect(text).toHaveValue("Hazlo");
      expect(screen.queryByText(/creado con tu indicación/)).toBeNull();

      await user.click(submit());
      await waitFor(() => {
        expect(mocked.startNewRun).toHaveBeenCalledTimes(2);
      });
      const [first, second] = mocked.startNewRun.mock.calls;
      expect(second?.[0].requestId).toBe(first?.[0].requestId);

      // Editar estrena requestId.
      await user.type(text, "!");
      await user.click(submit());
      await waitFor(() => {
        expect(mocked.startNewRun).toHaveBeenCalledTimes(3);
      });
      expect(mocked.startNewRun.mock.calls[2]?.[0].requestId).not.toBe(
        first?.[0].requestId,
      );
    },
  );

  it("run_active relee la mesa", async () => {
    const user = userEvent.setup();
    mocked.startNewRun.mockRejectedValue({
      code: "run_active",
      message: "La historia ya tiene un intento activo.",
      recoverable: true,
    } satisfies ErrorPayload);
    setup({ runs: [] });
    await user.click(await toggle());
    await user.type(await instructionBox(), "Hazlo");
    await screen.findByText("Repo g1 (/repos/g1)");
    await waitFor(() => {
      expect(screen.getByLabelText("Tope de gasto (USD)")).toBeEnabled();
    });
    const reads = mocked.listStoryRuns.mock.calls.length;
    await user.click(submit());
    expect(
      await screen.findByText(/No se pudo empezar: La historia ya tiene/),
    ).toBeVisible();
    await waitFor(() => {
      expect(mocked.listStoryRuns.mock.calls.length).toBeGreaterThan(reads);
    });
  });

  it("sin ningún adaptador configurado ofrece el asistente de conexión", async () => {
    const user = userEvent.setup();
    mocked.getRunSettings.mockResolvedValue(
      settings({ claudeAcpPath: null, codexAcpPath: null }),
    );
    setup({ runs: [] });
    // Plegado: la oferta aparece junto al botón.
    expect(
      await screen.findByText(/No hay ningún agente conectado/),
    ).toBeVisible();
    await user.click(await toggle());
    // Desplegado: dentro del formulario, en «Ejecutor».
    const group = await screen.findByRole("group", { name: "Ejecutor" });
    expect(
      await within(group).findByText(/No hay ningún agente conectado/),
    ).toBeVisible();
    expect(
      within(group).getByRole("button", { name: "Conectar un agente…" }),
    ).toBeVisible();
    expect(
      within(group).getByRole("radio", { name: CLAUDE_ACP_LABEL }),
    ).toBeDisabled();
  });

  it("la clave de API exige un tope en el campo", async () => {
    const user = userEvent.setup();
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    setup({ runs: [] });
    await user.click(await toggle());
    const option = await screen.findByRole("radio", {
      name: CLAUDE_API_KEY_LABEL,
    });
    await waitFor(() => {
      expect(option).toBeEnabled();
    });
    await user.clear(screen.getByLabelText("Tope de gasto (USD)"));
    expect(option).toBeDisabled();
    expect(option).toHaveAccessibleDescription(
      /exige un tope de gasto\. Escríbelo en «Tope de gasto \(USD\)»/,
    );
  });
});
