// HU-030: participantes de un intento (coordinador y subagentes) con su estado y su actividad
// actual, aviso `run-activity` agrupado y subagente de cada línea de salida.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../../contracts/generated/Agent";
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
        agents={null}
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
        agents={null}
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
        agents={null}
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
        agents={null}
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
        agents={null}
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
        agents={null}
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

  it("HU-031: un subagente asociado por el núcleo muestra el avatar y el nombre del Equipo", async () => {
    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0),
        participant(1, {
          declaredType: "lectora",
          agentId: "a2",
          description: "Leer a.txt",
        }),
      ],
      overflow: false,
    });
    const { container } = render(
      <RunParticipantsPanel
        agents={[
          teamAgent("a1", 1, "Jean Claude"),
          teamAgent("a2", 2, "Lectora"),
        ]}
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    const items = await screen.findAllByRole("listitem");
    const [coordinator, sub] = items as [HTMLElement, HTMLElement];
    expect(
      within(sub).getByText("Subagente 1 · Lectora (A-2)"),
    ).toBeInTheDocument();
    expect(sub.querySelectorAll("svg.pixel-avatar")).toHaveLength(1);
    expect(sub).not.toHaveTextContent("no es un agente del Equipo");
    // El coordinador no cambia: sin avatar de nadie.
    expect(within(coordinator).getByText("Coordinador")).toBeInTheDocument();
    expect(coordinator.querySelector("svg")).toBeNull();
    expect(container.querySelectorAll("svg.pixel-avatar")).toHaveLength(1);
  });

  it("HU-031: sin `agentId` es genérico aunque el tipo declarado se llame como un agente", async () => {
    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0),
        // El agente declara un tipo igual al nombre de un agente del Equipo: no basta.
        participant(1, { declaredType: "Lectora", agentId: null }),
        // El núcleo lo asoció a un agente que ya no está en la lista cargada.
        participant(2, { declaredType: "otra", agentId: "desconocido" }),
        // Genérico sin tipo declarado.
        participant(3),
      ],
      overflow: false,
    });
    const { container } = render(
      <RunParticipantsPanel
        agents={[teamAgent("a2", 2, "Lectora")]}
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    const items = await screen.findAllByRole("listitem");
    const [, impostor, missing, plain] = items as [
      HTMLElement,
      HTMLElement,
      HTMLElement,
      HTMLElement,
    ];
    expect(
      within(impostor).getByText("Subagente 1 «Lectora»"),
    ).toBeInTheDocument();
    expect(impostor).toHaveTextContent("no es un agente del Equipo");
    expect(impostor).not.toHaveTextContent("A-2");
    expect(within(missing).getByText("Subagente 2 «otra»")).toBeInTheDocument();
    expect(missing).toHaveTextContent("no es un agente del Equipo");
    expect(within(plain).getByText("Subagente 3")).toBeInTheDocument();
    expect(plain).not.toHaveTextContent("no es un agente del Equipo");
    expect(container.querySelector("svg")).toBeNull();
  });

  it("HU-031: sin la lista del Equipo, un subagente asociado se muestra como genérico", async () => {
    mocked.getRunParticipants.mockResolvedValue({
      participants: [
        participant(0),
        participant(1, { declaredType: "lectora", agentId: "a2" }),
      ],
      overflow: false,
    });
    const { container } = render(
      <RunParticipantsPanel
        agents={null}
        projectId="p1"
        runId="r1"
        live={false}
        refreshSignal={0}
      />,
    );
    expect(
      await screen.findByText("Subagente 1 «lectora»"),
    ).toBeInTheDocument();
    expect(container.querySelector("svg")).toBeNull();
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
