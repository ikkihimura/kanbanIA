// HU-030: participantes de un intento (coordinador y subagentes) con su estado y su actividad
// actual, aviso `run-activity` agrupado y subagente de cada línea de salida.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RunActivityChange } from "../../contracts/generated/RunActivityChange";
import type { RunParticipant } from "../../contracts/generated/RunParticipant";
import * as commands from "../../shared/ipc/commands";
import { RunOutputPanel } from "./RunOutputPanel";
import { RunParticipantsPanel } from "./RunParticipantsPanel";
import { RUN_ACTIVITY_BATCH_MS } from "./useRunActivity";

// Solo se simulan las llamadas IPC; errores y helpers son los reales.
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getRunParticipants: vi.fn(),
  getRunOutput: vi.fn(),
  onRunActivity: vi.fn(),
}));

const mocked = vi.mocked(commands);

type Handler = (change: RunActivityChange) => void;
const handlers = new Set<Handler>();

async function sleep(ms: number): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
  });
}

function emit(...changes: RunActivityChange[]): void {
  for (const change of changes) {
    act(() => {
      for (const handler of handlers) handler(change);
    });
  }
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
    ...fields,
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  handlers.clear();
  mocked.onRunActivity.mockImplementation((handler) => {
    handlers.add(handler);
    return Promise.resolve(() => {
      handlers.delete(handler);
    });
  });
});

describe("Participantes de un intento", () => {
  it("muestra coordinador y subagentes con estado y actividad en texto plano", async () => {
    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0, {
          activity: "Pensando…",
          activityKind: "thought",
        }),
        participant(1, {
          declaredType: "lector",
          description: "Leer <b>a.txt</b>",
          activity: "Read **a.txt**",
          activityKind: "tool",
        }),
        participant(2, {
          declaredType: "escritor",
          state: "waiting_permission",
          activity: "Voy a crear la nota.",
          activityKind: "message",
        }),
        participant(3, { state: "finished", endedAtMs: 9 }),
      ],
      overflow: false,
    });
    render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    const items = await screen.findAllByRole("listitem");
    expect(items).toHaveLength(4);
    const item = (position: number): HTMLElement => {
      const found = items[position];
      if (found === undefined) throw new Error("falta el participante");
      return found;
    };
    expect(mocked.getRunParticipants).toHaveBeenCalledWith("p1", "r1");

    expect(within(item(0)).getByText("Coordinador")).toBeInTheDocument();
    expect(within(item(0)).getByText("Trabajando")).toBeInTheDocument();
    expect(within(item(0)).getByText("Pensando…")).toBeInTheDocument();
    expect(within(item(0)).getByText(/Ahora \(pensamiento\)/)).toBeVisible();

    expect(
      within(item(1)).getByText("Subagente 1 «lector»"),
    ).toBeInTheDocument();
    // Datos del agente: texto plano, nunca HTML ni Markdown.
    expect(within(item(1)).getByText("Leer <b>a.txt</b>")).toBeInTheDocument();
    expect(within(item(1)).getByText("Read **a.txt**")).toBeInTheDocument();
    expect(item(1).querySelector("b")).toBeNull();
    expect(within(item(1)).getByText(/Ahora \(herramienta\)/)).toBeVisible();

    expect(within(item(2)).getByText("Esperando permiso")).toBeInTheDocument();
    expect(within(item(2)).getByText(/Ahora \(mensaje\)/)).toBeVisible();

    // Terminado: sin actividad, y sin el aviso de «sin actividad».
    expect(within(item(3)).getByText("Subagente 3")).toBeInTheDocument();
    expect(within(item(3)).getByText("Terminado")).toBeInTheDocument();
    expect(within(item(3)).queryByText(/Ahora/)).toBeNull();
    expect(within(item(3)).queryByText(/Sin actividad/)).toBeNull();
    expect(screen.queryByText(/más subagentes/)).toBeNull();
  });

  it("sin participantes, con error y con más subagentes de los que se distinguen", async () => {
    mocked.getRunParticipants.mockResolvedValueOnce({
      participants: [],
      overflow: false,
    });
    const { unmount } = render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    // Terminado: no se afirma que el agente no trabajó (puede ser un intento anterior).
    expect(
      await screen.findByText(/Sin datos de participantes/),
    ).toBeInTheDocument();
    unmount();

    mocked.getRunParticipants.mockResolvedValueOnce({
      participants: [],
      overflow: false,
    });
    const negotiating = render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={true}
        refreshSignal={0}
      />,
    );
    expect(
      await screen.findByText(/Todavía sin participantes/),
    ).toBeInTheDocument();
    negotiating.unmount();

    mocked.getRunParticipants.mockRejectedValueOnce({
      code: "storage_io",
      message: "No se pudo leer.",
      recoverable: true,
    });
    const second = render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No se pudieron leer los participantes",
    );
    second.unmount();

    mocked.getRunParticipants.mockResolvedValueOnce({
      participants: [participant(0)],
      overflow: true,
    });
    render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    expect(await screen.findByText(/más subagentes/)).toBeInTheDocument();
    expect(screen.getByText("Sin actividad reportada ahora.")).toBeVisible();
  });

  it("una ráfaga de avisos `run-activity` del intento da una sola lectura", async () => {
    mocked.getRunParticipants.mockResolvedValue({
      participants: [participant(0)],
      overflow: false,
    });
    render(
      <RunParticipantsPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    await screen.findByText("Coordinador");
    await waitFor(() => {
      expect(handlers.size).toBe(1);
    });
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);

    // Avisos de otro intento: no se relee.
    emit({ runId: "otro", storyId: "s1" });
    await sleep(RUN_ACTIVITY_BATCH_MS + 30);
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(1);

    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0),
        participant(1, { activity: "Read a.txt", activityKind: "tool" }),
      ],
      overflow: false,
    });
    emit(
      { runId: "r1", storyId: "s1" },
      { runId: "r1", storyId: "s1" },
      { runId: "r1", storyId: "s1" },
    );
    await sleep(RUN_ACTIVITY_BATCH_MS + 30);
    expect(mocked.getRunParticipants).toHaveBeenCalledTimes(2);
    expect(await screen.findByText("Read a.txt")).toBeInTheDocument();
  });

  it("un aviso mal formado se ignora", () => {
    expect(commands.isRunActivityChange({ runId: "r", storyId: "s" })).toBe(
      true,
    );
    expect(commands.isRunActivityChange({ runId: 1, storyId: "s" })).toBe(
      false,
    );
    expect(commands.isRunActivityChange(null)).toBe(false);
  });
});

describe("Salida con subagentes", () => {
  it("cada línea del agente indica el subagente que la produjo", async () => {
    mocked.getRunOutput.mockResolvedValue({
      lines: [
        {
          atMs: 1,
          stream: "agent",
          text: "Reparto el trabajo.",
          cut: false,
          kind: "message",
          participant: null,
        },
        {
          atMs: 2,
          stream: "agent",
          text: "«Read a.txt» · tipo: read · estado: en curso",
          cut: false,
          kind: "tool",
          participant: 2,
        },
      ],
      skippedCorrupt: 0,
      earlierDropped: false,
    });
    render(
      <RunOutputPanel
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    expect(
      await screen.findByText("[agente (reportado) · mensaje]"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("[agente (reportado) · subagente 2 · herramienta]"),
    ).toBeInTheDocument();
  });
});
