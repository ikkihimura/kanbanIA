// HU-034: edificio de proyectos. Una planta por proyecto, habitaciones por intento en marcha,
// lista equivalente y relectura con los avisos del host.
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../../contracts/generated/Agent";
import type { AgentChange } from "../../contracts/generated/AgentChange";
import type { BuildingFloor } from "../../contracts/generated/BuildingFloor";
import type { FloorRun } from "../../contracts/generated/FloorRun";
import type { RunActivityChange } from "../../contracts/generated/RunActivityChange";
import type { RunChange } from "../../contracts/generated/RunChange";
import * as commands from "../../shared/ipc/commands";
import {
  BUILDING_BATCH_MS,
  BUILDING_POLL_MS,
  BuildingView,
  type BuildingMode,
} from "./BuildingView";

// Solo se simulan las llamadas IPC; errores y helpers son los reales.
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getBuilding: vi.fn(),
  listAgents: vi.fn(),
  onRunChange: vi.fn(),
  onAgentChange: vi.fn(),
  onRunActivity: vi.fn(),
}));

const mocked = vi.mocked(commands);

const runChangeHandlers = new Set<(change: RunChange) => void>();
const agentChangeHandlers = new Set<(change: AgentChange) => void>();
const activityHandlers = new Set<(change: RunActivityChange) => void>();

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

function floorRun(fields: Partial<FloorRun> = {}): FloorRun {
  return {
    runId: "r1",
    runNumber: 1,
    state: "running",
    storyId: "s1",
    storyNumber: 7,
    storyTitle: "Listar recetas",
    agentId: "a1",
    agentNumber: 1,
    agentName: "Nombre del intento",
    waitingApproval: false,
    cancelRequested: false,
    waitingInstruction: false,
    workingSubagentIds: [],
    workingGenericSubagents: 0,
    usage: {
      inputTokens: null,
      outputTokens: null,
      costUsdMicros: null,
      cachedInputTokens: null,
    },
    costLimitUsdMicros: null,
    ...fields,
  };
}

function floor(
  projectId: string,
  projectName: string,
  fields: Partial<BuildingFloor> = {},
): BuildingFloor {
  return {
    projectId,
    projectName,
    runs: [],
    runsTruncated: false,
    waitingApprovals: 0,
    pendingDeliveries: 0,
    lastActivityAt: null,
    ...fields,
  };
}

const BUSY = floor("p1", "Recetario", {
  runs: [
    floorRun({
      workingSubagentIds: ["a2"],
      workingGenericSubagents: 2,
    }),
    floorRun({
      runId: "r2",
      runNumber: 3,
      storyId: "s2",
      storyNumber: 8,
      storyTitle: "Exportar CSV",
      agentId: "borrado",
      agentNumber: 9,
      agentName: "Zoe",
      waitingApproval: true,
    }),
  ],
  waitingApprovals: 1,
  pendingDeliveries: 3,
  lastActivityAt: "2026-11-30T10:00:00Z",
});
const QUIET = floor("p2", "Blog", {
  pendingDeliveries: 1,
  lastActivityAt: "2026-11-20T09:00:00Z",
});
const NEW = floor("p3", "Vacío");

const onOpenProject = vi.fn();
const onOpenStory = vi.fn();
const onGoToProjects = vi.fn();

function Harness({ initial = "building" }: { initial?: BuildingMode }) {
  const [mode, setMode] = useState<BuildingMode>(initial);
  return (
    <BuildingView
      mode={mode}
      onModeChange={setMode}
      onOpenProject={onOpenProject}
      onOpenStory={onOpenStory}
      onGoToProjects={onGoToProjects}
    />
  );
}

function setup(floors: BuildingFloor[], initial?: BuildingMode) {
  mocked.getBuilding.mockResolvedValue({ floors });
  return render(<Harness initial={initial} />);
}

/** Con reloj simulado: deja resolver las promesas pendientes sin avanzar el tiempo. */
async function settle(): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

async function advance(ms: number): Promise<void> {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  runChangeHandlers.clear();
  agentChangeHandlers.clear();
  activityHandlers.clear();
  mocked.listAgents.mockResolvedValue([
    teamAgent("a1", 1, "Ada"),
    teamAgent("a2", 2, "Beto"),
  ]);
  mocked.onRunChange.mockImplementation((handler) => {
    runChangeHandlers.add(handler);
    return Promise.resolve(() => {
      runChangeHandlers.delete(handler);
    });
  });
  mocked.onAgentChange.mockImplementation((handler) => {
    agentChangeHandlers.add(handler);
    return Promise.resolve(() => {
      agentChangeHandlers.delete(handler);
    });
  });
  mocked.onRunActivity.mockImplementation((handler) => {
    activityHandlers.add(handler);
    return Promise.resolve(() => {
      activityHandlers.delete(handler);
    });
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Edificio: plantas", () => {
  it("vacío: lo dice y lleva a «Proyectos»", async () => {
    const user = userEvent.setup();
    setup([]);
    expect(await screen.findByText(/todavía no hay proyectos/)).toBeVisible();
    expect(screen.queryByRole("list")).toBeNull();
    expect(
      screen.getByText(
        "0 proyectos · 0 intentos en marcha · 0 esperan permiso · 0 historias por revisar",
      ),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Ir a Proyectos" }));
    expect(onGoToProjects).toHaveBeenCalledTimes(1);
  });

  it("una planta sin intentos está tranquila: texto, insignias y ningún personaje", async () => {
    const { container } = setup([QUIET, NEW]);
    const floors = within(
      await screen.findByRole("list", { name: "Plantas" }),
    ).getAllByRole("listitem");
    expect(floors).toHaveLength(2);
    const [quiet, fresh] = floors;
    if (!quiet || !fresh) throw new Error("faltan plantas");

    expect(
      within(quiet).getByText(
        /^Sin actividad ahora · Última actividad: .*2026/,
      ),
    ).toBeVisible();
    expect(within(quiet).getByText("1 historia por revisar")).toBeVisible();
    expect(
      within(quiet).getByRole("button", {
        name: "Proyecto Blog: sin actividad ahora, 1 historia por revisar. Entrar",
      }),
    ).toBeVisible();
    // Sin intentos nunca hubo actividad que fechar.
    expect(within(fresh).getByText("Sin actividad ahora")).toBeVisible();
    expect(within(fresh).queryByText(/Última actividad/)).toBeNull();

    // Nada de personajes ni estados simulados.
    expect(
      container.querySelector(
        ".character-sprite:not(.character-sprite--generic)",
      ),
    ).toBeNull();
    expect(screen.queryByTestId("generic-figure")).toBeNull();
    expect(container.querySelector(".room")).toBeNull();
    expect(
      screen.queryByText(/En ejecución|Espera permiso|Preparando/),
    ).toBeNull();
    expect(
      screen.getByText(
        "2 proyectos · 0 intentos en marcha · 0 esperan permiso · 1 historia por revisar",
      ),
    ).toBeVisible();
  });

  it("una planta con dos intentos: habitaciones con coordinador, subagentes y estado", async () => {
    setup([BUSY, QUIET]);
    const rooms = within(
      await screen.findByRole("list", {
        name: "Intentos en marcha de Recetario",
      }),
    ).getAllByRole("listitem");
    expect(rooms).toHaveLength(2);
    const [first, second] = rooms;
    if (!first || !second) throw new Error("faltan habitaciones");

    // Coordinador del Equipo: su nombre actual y su avatar.
    expect(await within(first).findByText("Ada (A-1)")).toBeVisible();
    expect(within(first).getByText("Listar recetas")).toBeVisible();
    expect(within(first).getByText("#7")).toBeVisible();
    expect(within(first).queryByTestId("generic-figure")).toBeNull();
    // Subagentes: el del Equipo con su avatar pequeño y los genéricos contados.
    expect(
      first.querySelectorAll(
        ".character-sprite:not(.character-sprite--generic)",
      ),
    ).toHaveLength(2);
    expect(within(first).getByText(/Beto \(A-2\)/)).toBeVisible();
    expect(within(first).getByText(/\+2 genéricos/)).toBeVisible();
    expect(within(first).getByText("En ejecución")).toBeVisible();
    expect(
      within(first).getByRole("button", {
        name: "#7 Listar recetas · Intento #1 · En ejecución · coordinador Ada (A-1) · subagentes trabajando: Beto (A-2), 2 genéricos · coste estimado: no disponible (sin tope). Abrir su mesa",
      }),
    ).toBeVisible();

    // Coordinador que ya no está en el Equipo: su nombre con la silueta, sin avatar de nadie.
    expect(within(second).getByText("Zoe (A-9)")).toBeVisible();
    expect(within(second).getByTestId("generic-figure")).toBeVisible();
    expect(
      second.querySelector(".character-sprite:not(.character-sprite--generic)"),
    ).toBeNull();
    expect(within(second).getByText("Espera permiso")).toBeVisible();
    expect(within(second).queryByText(/genérico/)).toBeNull();

    // Planta: nombre accesible completo e insignias en texto.
    const plate = screen.getByRole("button", {
      name: "Proyecto Recetario: 2 intentos en marcha, 1 espera permiso, 3 historias por revisar. Entrar",
    });
    expect(plate).toBeVisible();
    expect(screen.getByText("1 espera permiso")).toBeVisible();
    expect(screen.getByText("3 historias por revisar")).toBeVisible();
    expect(
      screen.getByText(
        "2 proyectos · 2 intentos en marcha · 1 espera permiso · 4 historias por revisar",
      ),
    ).toBeVisible();
  });

  it("«espera permiso» lo decide el booleano, no el estado del intento", async () => {
    setup([
      floor("p1", "Recetario", {
        runs: [
          floorRun({ runId: "r1", state: "running", waitingApproval: true }),
          floorRun({
            runId: "r2",
            storyId: "s2",
            storyNumber: 8,
            state: "waiting_approval",
            waitingApproval: false,
          }),
          floorRun({
            runId: "r3",
            storyId: "s3",
            storyNumber: 9,
            state: "preparing",
          }),
        ],
      }),
    ]);
    const rooms = within(
      await screen.findByRole("list", { name: /Intentos en marcha/ }),
    ).getAllByRole("listitem");
    expect(
      rooms.map(
        (room) =>
          within(room).getByText(/^(Espera permiso|En ejecución|Preparando)$/)
            .textContent,
      ),
    ).toEqual(["Espera permiso", "En ejecución", "Preparando"]);
  });

  it("insignias en plural, intentos truncados y subagente del Equipo que no se encuentra", async () => {
    setup([
      floor("p1", "Recetario", {
        runs: [floorRun({ workingSubagentIds: ["a2", "ya-no-esta"] })],
        runsTruncated: true,
        waitingApprovals: 2,
        pendingDeliveries: 1,
      }),
    ]);
    expect(await screen.findByText("y más intentos…")).toBeVisible();
    expect(screen.getByText("2 esperan permiso")).toBeVisible();
    expect(screen.getByText("1 historia por revisar")).toBeVisible();
    expect(await screen.findByText(/Beto \(A-2\)/)).toBeVisible();
    expect(screen.getByText(/\+1 del Equipo/)).toBeVisible();
    expect(
      screen.getByText(
        "1 proyecto · 1 intento o más en marcha · 2 esperan permiso · 1 historia por revisar",
      ),
    ).toBeVisible();
    expect(
      screen.getByRole("button", {
        name: /^Proyecto Recetario: 1 intento o más en marcha, 2 esperan permiso, 1 historia por revisar\. Entrar$/,
      }),
    ).toBeVisible();
  });

  it("la planta abre el proyecto y la habitación, la historia", async () => {
    const user = userEvent.setup();
    setup([BUSY, QUIET]);
    await user.click(
      await screen.findByRole("button", { name: /^Proyecto Blog: .*Entrar$/ }),
    );
    expect(onOpenProject).toHaveBeenCalledWith("p2");
    await user.click(
      screen.getByRole("button", { name: /^#8 Exportar CSV .*Abrir su mesa$/ }),
    );
    expect(onOpenStory).toHaveBeenCalledWith("p1", "s2");
  });

  it("todo se alcanza con el teclado, en orden: vista, planta, habitaciones", async () => {
    const user = userEvent.setup();
    setup([BUSY]);
    await screen.findByRole("list", { name: "Plantas" });
    const reached: string[] = [];
    for (let i = 0; i < 6; i++) {
      await user.tab();
      reached.push(
        document.activeElement?.getAttribute("aria-label") ??
          document.activeElement?.textContent ??
          "",
      );
    }
    expect(reached[0]).toBe("Edificio");
    expect(reached[1]).toBe("Lista");
    expect(reached[2]).toBe("Actualizar el edificio");
    expect(reached[3]).toMatch(/^Proyecto Recetario/);
    expect(reached[4]).toMatch(/^#7 Listar recetas/);
    expect(reached[5]).toMatch(/^#8 Exportar CSV/);
  });

  it("sin estilos en línea (CSP), en el dibujo y en la lista", async () => {
    const user = userEvent.setup();
    const { container } = setup([BUSY, QUIET, NEW]);
    await screen.findByText("Ada (A-1)");
    expect(container.querySelector("[style]")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Lista" }));
    await screen.findByRole("table");
    expect(container.querySelector("[style]")).toBeNull();
  });
});

describe("Edificio: foco y cancelación", () => {
  it("al montarse, el foco va a su título", async () => {
    setup([QUIET]);
    expect(
      screen.getByRole("heading", { level: 1, name: "Edificio" }),
    ).toHaveFocus();
    await screen.findByText("Blog");
    expect(
      screen.getByRole("heading", { level: 1, name: "Edificio" }),
    ).toHaveFocus();
  });

  it("«Cancelando» manda sobre los demás estados, con insignia neutra, también en la lista", async () => {
    const user = userEvent.setup();
    setup([
      floor("p1", "Recetario", {
        runs: [
          floorRun({ cancelRequested: true, waitingApproval: true }),
          floorRun({
            runId: "r2",
            storyId: "s2",
            storyNumber: 8,
            state: "preparing",
            cancelRequested: true,
          }),
        ],
        waitingApprovals: 1,
      }),
    ]);
    const rooms = within(
      await screen.findByRole("list", { name: /Intentos en marcha/ }),
    ).getAllByRole("listitem");
    for (const room of rooms) {
      const badge = within(room).getByText("Cancelando");
      expect(badge).toHaveClass("badge");
      expect(badge).not.toHaveClass("badge--ok");
      expect(badge).not.toHaveClass("badge--warn");
      expect(
        within(room).queryByText(/^(Espera permiso|En ejecución|Preparando)$/),
      ).toBeNull();
    }
    expect(
      screen.getByRole("button", {
        name: /^#7 Listar recetas · Intento #1 · Cancelando · coordinador .*Abrir su mesa$/,
      }),
    ).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Lista" }));
    expect(
      within(screen.getByRole("table"))
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual([
      expect.stringMatching(/^#7 Listar recetas · Intento #1 · Cancelando · /),
      expect.stringMatching(/^#8 Listar recetas · Intento #1 · Cancelando · /),
    ]);
  });
});

describe("Edificio: sesiones que esperan una indicación (HU-048)", () => {
  it("«Espera tu indicación» con su habitación, por debajo de cancelar y del permiso, también en la lista", async () => {
    const user = userEvent.setup();
    const waiting = { state: "waiting_instruction", waitingInstruction: true };
    setup([
      floor("p1", "Recetario", {
        runs: [
          floorRun({ ...waiting } as Partial<FloorRun>),
          floorRun({
            ...waiting,
            runId: "r2",
            storyId: "s2",
            storyNumber: 8,
            cancelRequested: true,
          } as Partial<FloorRun>),
          floorRun({
            runId: "r3",
            storyId: "s3",
            storyNumber: 9,
            waitingInstruction: true,
            waitingApproval: true,
          }),
          floorRun({ runId: "r4", storyId: "s4", storyNumber: 10 }),
        ],
        waitingApprovals: 1,
      }),
    ]);
    const rooms = within(
      await screen.findByRole("list", { name: /Intentos en marcha/ }),
    ).getAllByRole("listitem");
    const status =
      /^(Espera tu indicación|Espera permiso|En ejecución|Cancelando)$/;
    expect(
      rooms.map((room) => within(room).getByText(status).textContent),
    ).toEqual([
      "Espera tu indicación",
      "Cancelando",
      "Espera permiso",
      "En ejecución",
    ]);
    const first = rooms[0];
    if (!first) throw new Error("falta la habitación");
    expect(within(first).getByText("Espera tu indicación")).toHaveClass(
      "badge--warn",
    );
    expect(rooms.map((room) => room.querySelector(".room")?.className)).toEqual(
      [
        "room room--idle",
        "room room--cancelling",
        "room room--waiting",
        "room",
      ],
    );
    expect(
      screen.getByRole("button", {
        name: /^#7 Listar recetas · Intento #1 · Espera tu indicación · coordinador .*Abrir su mesa$/,
      }),
    ).toBeVisible();
    // Planta y resumen lo cuentan en texto (solo la que de verdad se muestra así).
    expect(
      screen.getByText(/· 1 espera permiso · 1 espera tu indicación ·/),
    ).toBeVisible();
    expect(
      screen.getByRole("button", {
        name: /^Proyecto Recetario: .*1 espera tu indicación/,
      }),
    ).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Lista" }));
    expect(
      within(screen.getByRole("table"))
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual([
      expect.stringMatching(
        /^#7 Listar recetas · Intento #1 · Espera tu indicación · /,
      ),
      expect.stringMatching(/^#8 Listar recetas · Intento #1 · Cancelando · /),
      expect.stringMatching(
        /^#9 Listar recetas · Intento #1 · Espera permiso · /,
      ),
      expect.stringMatching(
        /^#10 Listar recetas · Intento #1 · En ejecución · /,
      ),
    ]);
  });

  it("sin sesiones en espera el resumen no las menciona", async () => {
    setup([floor("p1", "Recetario", { runs: [floorRun()] })]);
    await screen.findByRole("list", { name: /Intentos en marcha/ });
    expect(screen.queryByText(/tu indicación/)).toBeNull();
  });
});

describe("Edificio: muchos proyectos y lista", () => {
  const MANY = Array.from({ length: 40 }, (_, i) =>
    floor(`p${String(i)}`, `Proyecto ${String(40 - i)}`, {
      runs:
        i < 3
          ? [
              floorRun({
                runId: `r${String(i)}`,
                storyId: `s${String(i)}`,
                storyNumber: i + 1,
              }),
            ]
          : [],
      waitingApprovals: i === 0 ? 1 : 0,
    }),
  );

  it("40 proyectos: una planta por cada uno, en el orden del núcleo, dentro de una zona desplazable", async () => {
    setup(MANY);
    const region = await screen.findByRole("region", {
      name: "Edificio de proyectos",
    });
    const floors = within(region).getByRole("list", { name: "Plantas" });
    // Hijos directos: las plantas (las habitaciones son listas anidadas).
    const names = Array.from(floors.children).map(
      (item) => item.querySelector(".floor__name")?.textContent,
    );
    expect(names).toHaveLength(40);
    expect(names).toEqual(MANY.map((f) => f.projectName));
    // La cabecera con el resumen queda fuera de la zona que se desplaza.
    const summary = screen.getByText(
      "40 proyectos · 3 intentos en marcha · 1 espera permiso · 0 historias por revisar",
    );
    expect(region).not.toContainElement(summary);
    expect(region).toHaveAccessibleDescription(
      "40 proyectos · 3 intentos en marcha · 1 espera permiso · 0 historias por revisar",
    );
  });

  it("«Lista» muestra los mismos datos y los mismos destinos en una tabla", async () => {
    const user = userEvent.setup();
    setup([BUSY, QUIET, NEW]);
    await screen.findByText("Ada (A-1)");
    const toggle = screen.getByRole("group", { name: "Vista" });
    expect(
      within(toggle).getByRole("button", { name: "Edificio" }),
    ).toHaveAttribute("aria-pressed", "true");

    await user.click(within(toggle).getByRole("button", { name: "Lista" }));
    expect(
      within(toggle).getByRole("button", { name: "Lista" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("list", { name: "Plantas" })).toBeNull();
    const table = screen.getByRole("table");
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((h) => h.textContent),
    ).toEqual([
      "Proyecto",
      "Intentos en marcha",
      "Esperan permiso",
      "Historias por revisar",
      "Última actividad",
    ]);
    const rows = within(table).getAllByRole("row").slice(1);
    expect(
      rows.map((row) => within(row).getByRole("rowheader").textContent),
    ).toEqual(["Recetario", "Blog", "Vacío"]);
    const [busy, quiet, fresh] = rows;
    if (!busy || !quiet || !fresh) throw new Error("faltan filas");

    const cells = (row: HTMLElement) =>
      within(row)
        .getAllByRole("cell")
        .map((c) => c.textContent);
    expect(cells(quiet)[0]).toBe("Sin actividad ahora");
    expect(cells(quiet).slice(1, 3)).toEqual(["0", "1"]);
    expect(cells(quiet)[3]).toMatch(/2026/);
    expect(cells(fresh)).toEqual([
      "Sin actividad ahora",
      "0",
      "0",
      "Sin intentos",
    ]);
    expect(cells(busy).slice(1, 3)).toEqual(["1", "3"]);
    expect(
      within(busy)
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual([
      "#7 Listar recetas · Intento #1 · En ejecución · coordinador Ada (A-1) · subagentes trabajando: Beto (A-2), 2 genéricos · coste estimado: no disponible (sin tope)",
      "#8 Exportar CSV · Intento #3 · Espera permiso · coordinador Zoe (A-9) · coste estimado: no disponible (sin tope)",
    ]);

    // Los mismos destinos que el dibujo.
    await user.click(
      within(busy).getByRole("button", { name: "Entrar en Recetario" }),
    );
    expect(onOpenProject).toHaveBeenCalledWith("p1");
    await user.click(
      within(busy).getByRole("button", { name: /^#8 Exportar CSV/ }),
    );
    expect(onOpenStory).toHaveBeenCalledWith("p1", "s2");
    // Una sola lectura sirve a las dos vistas.
    expect(mocked.getBuilding).toHaveBeenCalledTimes(1);
  });

  it("40 proyectos en la lista: 40 filas en el mismo orden", async () => {
    setup(MANY, "list");
    const table = await screen.findByRole("table");
    expect(
      within(table)
        .getAllByRole("rowheader")
        .map((h) => h.textContent),
    ).toEqual(MANY.map((f) => f.projectName));
  });
});

describe("Edificio: relecturas", () => {
  const emitAll = () => {
    act(() => {
      for (const handler of runChangeHandlers) {
        handler({ runIds: ["r1"], storyIds: ["s1"] });
        handler({ runIds: ["x"], storyIds: ["otra"] });
      }
      for (const handler of agentChangeHandlers) {
        handler({ projectId: "p1", storyIds: ["s1"] });
        handler({ projectId: "p9", storyIds: ["s5"] });
      }
      for (const handler of activityHandlers) {
        handler({ runId: "r1", storyId: "s1" });
        handler({ runId: "r2", storyId: "s2" });
      }
    });
  };
  const emitRunChange = () => {
    act(() => {
      for (const handler of runChangeHandlers)
        handler({ runIds: ["r1"], storyIds: ["s1"] });
    });
  };
  const withGenerics = (count: number) => ({
    floors: [
      floor("p1", "Recetario", {
        runs: [floorRun({ workingGenericSubagents: count })],
      }),
    ],
  });
  function deferred() {
    let resolve: (value: { floors: BuildingFloor[] }) => void = () => undefined;
    const promise = new Promise<{ floors: BuildingFloor[] }>((r) => {
      resolve = r;
    });
    return { promise, resolve };
  }

  it("una ráfaga por los tres canales da una sola lectura; cada canal por separado, también", async () => {
    vi.useFakeTimers();
    setup([BUSY]);
    await settle();
    expect(mocked.getBuilding).toHaveBeenCalledTimes(1);

    emitAll();
    await advance(BUILDING_BATCH_MS - 1);
    emitAll();
    expect(mocked.getBuilding).toHaveBeenCalledTimes(1);
    await advance(1);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);
    // La ventana ya se cerró: no queda ninguna lectura más por esa ráfaga.
    await advance(BUILDING_BATCH_MS * 4);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);

    // Cada canal, por sí solo, relee (de cualquier proyecto o intento).
    const channels = [
      () => {
        for (const handler of runChangeHandlers)
          handler({ runIds: ["x"], storyIds: ["otra"] });
      },
      () => {
        for (const handler of agentChangeHandlers)
          handler({ projectId: "p9", storyIds: ["s5"] });
      },
      () => {
        for (const handler of activityHandlers)
          handler({ runId: "r9", storyId: "s9" });
      },
    ];
    let expected = 2;
    for (const emit of channels) {
      act(emit);
      await advance(BUILDING_BATCH_MS);
      expected += 1;
      expect(mocked.getBuilding).toHaveBeenCalledTimes(expected);
    }
  });

  it("un aviso durante una lectura lenta: exactamente una más al terminar, y las dos respuestas se muestran", async () => {
    vi.useFakeTimers();
    setup([BUSY]);
    await settle();

    const slow = deferred();
    const next = deferred();
    mocked.getBuilding
      .mockReturnValueOnce(slow.promise)
      .mockReturnValueOnce(next.promise);
    emitRunChange();
    await advance(BUILDING_BATCH_MS);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);

    // Llegan más avisos (varias ventanas) con la lectura aún en vuelo: no se lanza otra.
    emitAll();
    await advance(BUILDING_BATCH_MS);
    emitAll();
    await advance(BUILDING_BATCH_MS * 3);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);

    // La respuesta lenta no se descarta…
    await act(async () => {
      slow.resolve(withGenerics(4));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByText(/\+4 genéricos/)).toBeInTheDocument();
    // …y lo pendiente da una sola lectura más.
    expect(mocked.getBuilding).toHaveBeenCalledTimes(3);
    await act(async () => {
      next.resolve(withGenerics(6));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByText(/\+6 genéricos/)).toBeInTheDocument();
    await advance(BUILDING_BATCH_MS * 4);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(3);
  });

  it("con la ventana oculta no lee; al volver, una sola vez", async () => {
    vi.useFakeTimers();
    setup([BUSY]);
    await settle();
    const visibility = vi
      .spyOn(document, "visibilityState", "get")
      .mockReturnValue("hidden");

    emitAll();
    await advance(BUILDING_BATCH_MS);
    emitAll();
    await advance(BUILDING_BATCH_MS);
    // Tampoco el intervalo de respaldo.
    await advance(BUILDING_POLL_MS * 2);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(1);

    mocked.getBuilding.mockResolvedValue(withGenerics(7));
    visibility.mockReturnValue("visible");
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);
    expect(screen.getByText(/\+7 genéricos/)).toBeInTheDocument();
    // Sin nada pendiente, volver a la ventana no relee.
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);
  });

  it("intervalo de respaldo solo con intentos en marcha; al desmontar no queda nada", async () => {
    vi.useFakeTimers();
    const view = setup([BUSY]);
    await settle();
    await advance(BUILDING_POLL_MS + BUILDING_BATCH_MS);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);

    // Sin intentos en marcha el intervalo se detiene.
    mocked.getBuilding.mockResolvedValue({ floors: [QUIET] });
    await advance(BUILDING_POLL_MS);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(3);
    await advance(BUILDING_POLL_MS * 3);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(3);

    emitRunChange();
    view.unmount();
    expect(runChangeHandlers.size).toBe(0);
    expect(agentChangeHandlers.size).toBe(0);
    expect(activityHandlers.size).toBe(0);
    await vi.advanceTimersByTimeAsync(BUILDING_POLL_MS * 2);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(3);
  });

  it("«Actualizar» relee al momento, también con el edificio tranquilo", async () => {
    const user = userEvent.setup();
    setup([QUIET]);
    await screen.findByText("Blog");
    mocked.getBuilding.mockResolvedValue({ floors: [QUIET, NEW] });
    await user.click(
      screen.getByRole("button", { name: "Actualizar el edificio" }),
    );
    expect(await screen.findByText("Vacío")).toBeVisible();
    expect(mocked.getBuilding).toHaveBeenCalledTimes(2);
  });

  it("un edificio tranquilo no se relee por intervalo", async () => {
    vi.useFakeTimers();
    setup([QUIET, NEW]);
    await settle();
    await advance(BUILDING_POLL_MS * 3);
    expect(mocked.getBuilding).toHaveBeenCalledTimes(1);
  });

  it("error de lectura: alerta con reintento", async () => {
    const user = userEvent.setup();
    mocked.getBuilding.mockRejectedValueOnce(new Error("fallo"));
    mocked.getBuilding.mockResolvedValue({ floors: [QUIET] });
    render(<Harness />);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudo leer el edificio/,
    );
    await user.click(screen.getByRole("button", { name: "Reintentar" }));
    expect(await screen.findByText("Blog")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("si falla una relectura, conserva el edificio y lo avisa; reintentar lo quita", async () => {
    vi.useFakeTimers();
    setup([BUSY]);
    await settle();
    mocked.getBuilding.mockRejectedValueOnce(new Error("fallo"));
    emitRunChange();
    await advance(BUILDING_BATCH_MS);
    expect(screen.getByRole("alert")).toHaveTextContent(
      /No se pudo leer el edificio.*lo último que se leyó/,
    );
    expect(screen.getByText("Listar recetas")).toBeInTheDocument();

    act(() => {
      screen.getByRole("button", { name: "Reintentar" }).click();
    });
    await settle();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Listar recetas")).toBeInTheDocument();
  });

  it("sin el Equipo: nombres del intento con silueta y una alerta con reintento", async () => {
    const user = userEvent.setup();
    mocked.listAgents.mockRejectedValueOnce(new Error("fallo"));
    const { container } = setup([BUSY]);
    expect(await screen.findByText("Nombre del intento (A-1)")).toBeVisible();
    expect(
      container.querySelector(
        ".character-sprite:not(.character-sprite--generic)",
      ),
    ).toBeNull();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudo leer el Equipo/,
    );
    await user.click(
      screen.getByRole("button", { name: "Reintentar leer el Equipo" }),
    );
    expect(await screen.findByText("Ada (A-1)")).toBeVisible();
  });
});

describe("Edificio: coste estimado de los intentos en marcha (HU-038)", () => {
  const COSTLY = floor("p1", "Recetario", {
    runs: [
      floorRun({
        costLimitUsdMicros: 2_500_000,
        usage: {
          inputTokens: 100,
          outputTokens: 50,
          cachedInputTokens: null,
          costUsdMicros: 420_000,
        },
      }),
      floorRun({ runId: "r2", storyId: "s2", storyNumber: 8 }),
    ],
  });

  it("cada habitación dice su coste estimado; sin informar, «no disponible», nunca 0", async () => {
    setup([COSTLY]);
    const rooms = within(
      await screen.findByRole("list", { name: /Intentos en marcha/ }),
    ).getAllByRole("listitem");
    const [known, unknown] = rooms;
    if (!known || !unknown) throw new Error("faltan habitaciones");
    expect(
      within(known).getByText(/^Coste estimado: 0,42 USD de 2,50 USD$/),
    ).toBeVisible();
    expect(
      within(unknown).getByText("Coste estimado: no disponible (sin tope)"),
    ).toBeVisible();
    expect(unknown).not.toHaveTextContent(/0,00/);
    expect(
      within(known).getByRole("button", {
        name: /coste estimado: 0,42 USD de 2,50 USD\. Abrir su mesa$/,
      }),
    ).toBeVisible();
  });

  it("la vista de lista lleva el mismo dato", async () => {
    setup([COSTLY], "list");
    const items = within(await screen.findByRole("table")).getAllByRole(
      "listitem",
    );
    expect(items[0]).toHaveTextContent(/coste estimado: 0,42 USD de 2,50 USD$/);
    expect(items[1]).toHaveTextContent(
      /coste estimado: no disponible \(sin tope\)$/,
    );
  });
});
