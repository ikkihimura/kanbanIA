import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../../contracts/generated/Agent";
import type { BuildingFloor } from "../../contracts/generated/BuildingFloor";
import type { FloorRun } from "../../contracts/generated/FloorRun";
import type { RunActivityChange } from "../../contracts/generated/RunActivityChange";
import type { RunChange } from "../../contracts/generated/RunChange";
import type { StoryClaim } from "../../contracts/generated/StoryClaim";
import type { StoryDetail } from "../../contracts/generated/StoryDetail";
import type { StorySummary } from "../../contracts/generated/StorySummary";
import * as commands from "../../shared/ipc/commands";
import { emitAgentChange, fakeAgentChanges } from "../../test/agentChanges";
import { BUILDING_BATCH_MS } from "../building/useBuildingOverview";
import { RUN_CHANGE_BATCH_MS } from "../runs/useRunChanges";
import { Board } from "./Board";
import { applyMove } from "./boardModel";
import { card, column } from "./boardFixtures";

vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  listColumns: vi.fn(),
  listStories: vi.fn(),
  listEpics: vi.fn(),
  listAgents: vi.fn(),
  moveStory: vi.fn(),
  getStory: vi.fn(),
  acceptStory: vi.fn(),
  listActiveClaims: vi.fn(),
  listWaitingApprovals: vi.fn(),
  onAgentChange: vi.fn(),
  onRunChange: vi.fn(),
  onRunActivity: vi.fn(),
  getBuilding: vi.fn(),
  startNewRun: vi.fn(),
  createRun: vi.fn(),
  startRun: vi.fn(),
}));

const mocked = vi.mocked(commands);

const columns = [
  column("todo", 0, { name: "Por hacer", category: "ready" }),
  column("doing", 1, { name: "En curso", wipLimit: 2 }),
  column("done", 2, { name: "Hecho", category: "done" }),
];

let server: StorySummary[];

function onServer(id: string): StorySummary {
  const found = server.find((s) => s.id === id);
  if (!found) throw new Error(`sin historia ${id}`);
  return found;
}

function cardIn(columnName: string, number: number) {
  return within(screen.getByRole("group", { name: columnName })).getByRole(
    "button",
    { name: new RegExp(`^#${String(number)} `) },
  );
}

function queryCardIn(columnName: string, number: number) {
  return within(screen.getByRole("group", { name: columnName })).queryByRole(
    "button",
    { name: new RegExp(`^#${String(number)} `) },
  );
}

function claimOf(storyId: string, expiresAt: string): StoryClaim {
  return {
    claimId: `c-${storyId}`,
    storyId,
    storyNumber: Number(storyId.replace(/\D/g, "")),
    owner: { agentId: "a1", agentNumber: 1, agentName: "Jean Claude" },
    claimedAt: "2026-11-12T10:00:00Z",
    expiresAt,
    renewedAt: null,
  };
}

function renderBoard() {
  const onOpenStory = vi.fn();
  render(<Board projectId="p1" onOpenStory={onOpenStory} />);
  return { onOpenStory };
}

type RunHandler = (change: RunChange) => void;
const runHandlers = new Set<RunHandler>();

beforeEach(() => {
  vi.clearAllMocks();
  fakeAgentChanges(mocked.onAgentChange);
  runHandlers.clear();
  mocked.onRunChange.mockImplementation((handler) => {
    runHandlers.add(handler);
    return Promise.resolve(() => {
      runHandlers.delete(handler);
    });
  });
  mocked.listWaitingApprovals.mockResolvedValue([]);
  // Indicadores de intentos (HU-035): por defecto, ningún intento en marcha.
  mocked.getBuilding.mockResolvedValue({ floors: [] });
  mocked.onRunActivity.mockResolvedValue(() => undefined);
  server = [
    card("s1", "todo", 0, {
      title: "Login",
      priority: "high",
      epicId: "e1",
      agentId: "a1",
    }),
    card("s2", "todo", 1, { title: "API", blockerReason: "Falta acceso" }),
    card("s3", "doing", 0, { title: "Pantalla", pendingPrerequisites: 1 }),
    card("s4", "done", 0, {
      title: "Base",
      acceptedAt: "2026-11-01T00:00:00Z",
    }),
    card("s5", "todo", null, { title: "Archivada" }),
  ];
  mocked.listColumns.mockResolvedValue(columns);
  mocked.listStories.mockImplementation(() => Promise.resolve(server));
  mocked.listActiveClaims.mockResolvedValue([]);
  mocked.listEpics.mockResolvedValue([
    {
      id: "e1",
      projectId: "p1",
      number: 1,
      title: "Acceso",
      description: "",
      revision: 1,
    } as never,
  ]);
  mocked.listAgents.mockResolvedValue([
    {
      id: "a1",
      number: 1,
      name: "Jean Claude",
      avatar: { base: 0, hair: 0, eyes: 0, accessory: 0, palette: 0 },
    } as never,
  ]);
});

afterEach(() => {
  vi.useRealTimers();
});

describe("Board", () => {
  it("muestra columnas, WIP y la información de cada tarjeta", async () => {
    renderBoard();
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    const item = login.closest("li");
    if (!item) throw new Error("sin tarjeta");
    expect(item).toHaveTextContent("Prioridad alta · E-1");
    expect(item).toHaveTextContent("Jean Claude");
    expect(screen.getByText("Bloqueada: Falta acceso")).toBeInTheDocument();
    expect(screen.getByText("Espera 1 prerequisito")).toBeInTheDocument();
    expect(screen.getByText("✓ Aceptada")).toBeInTheDocument();
    expect(screen.getByText("1 / 2 WIP")).toBeInTheDocument();
    expect(screen.queryByText(/Archivada/)).not.toBeInTheDocument();
  });

  it("muestra en la tarjeta quién la reclamó y cuándo vence", async () => {
    const expiresAt = "2099-11-12T10:30:00Z";
    mocked.listActiveClaims.mockResolvedValue([claimOf("s1", expiresAt)]);
    renderBoard();

    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    const hour = new Date(expiresAt).toLocaleTimeString("es", {
      hour: "2-digit",
      minute: "2-digit",
    });
    const text = `Reclamada por MCP (reportado): Jean Claude · vence ${hour}`;
    const item = login.closest("li");
    if (!item) throw new Error("sin tarjeta");
    expect(await within(item).findByText(text)).toBeInTheDocument();
    // Se anuncia al enfocar la tarjeta, no solo se ve.
    expect(login).toHaveAccessibleDescription(expect.stringContaining(text));
    expect(mocked.listActiveClaims).toHaveBeenCalledWith("p1");

    const api = screen.getByRole("button", { name: /^#2 API/ }).closest("li");
    if (!api) throw new Error("sin tarjeta");
    expect(api).not.toHaveTextContent(/Reclamada/);
    expect(screen.getAllByText(/Reclamada por/)).toHaveLength(1);
  });

  it("una tarjeta con un permiso pendiente lleva la insignia y marca el avatar (HU-020)", async () => {
    renderBoard();
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    expect(screen.queryByText("Espera tu permiso")).not.toBeInTheDocument();
    expect(mocked.listWaitingApprovals).toHaveBeenCalledWith("p1");

    // Un aviso `run-change` vuelve a leer los permisos pendientes de la base.
    mocked.listWaitingApprovals.mockResolvedValue([
      {
        storyId: "s1",
        storyNumber: 1,
        storyTitle: "Login",
        runId: "r1",
        runNumber: 1,
        agentId: "a1",
        pending: 1,
        since: "2026-11-12T10:00:00Z",
      },
    ]);
    await waitFor(() => {
      expect(runHandlers.size).toBeGreaterThan(0);
    });
    act(() => {
      for (const handler of runHandlers)
        handler({ runIds: ["r1"], storyIds: ["s1"] });
    });
    await act(async () => {
      await new Promise((resolve) =>
        setTimeout(resolve, RUN_CHANGE_BATCH_MS + 20),
      );
    });

    const item = login.closest("li");
    if (!item) throw new Error("sin tarjeta");
    expect(
      await within(item).findByText("Espera tu permiso"),
    ).toBeInTheDocument();
    // Se anuncia al enfocar la tarjeta, no solo se ve.
    expect(login).toHaveAccessibleDescription(/^Espera tu permiso/);
    expect(item.querySelector(".card__agent--waiting")).toHaveTextContent(
      "Jean Claude",
    );
    // Las demás tarjetas no la llevan.
    expect(screen.getAllByText("Espera tu permiso")).toHaveLength(1);
    expect(document.querySelectorAll(".card__agent--waiting")).toHaveLength(1);
  });

  it("la etiqueta del reclamo desaparece al vencer, sin recargar", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date("2026-11-12T10:20:00Z"));
    mocked.listActiveClaims.mockResolvedValue([
      claimOf("s1", "2026-11-12T10:30:00Z"),
      claimOf("s2", "2026-11-12T10:40:00Z"),
    ]);
    renderBoard();

    expect(await screen.findAllByText(/Reclamada por/)).toHaveLength(2);
    // Los efectos (que programan el temporizador) se ejecutan antes de avanzar el reloj.
    await act(async () => {
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10 * 60 * 1000 + 10);
    });
    const login = screen.getByRole("button", { name: /^#1 Login/ });
    expect(login.closest("li")).not.toHaveTextContent(/Reclamada/);
    expect(login).not.toHaveAccessibleDescription(/Reclamada/);
    expect(screen.getAllByText(/Reclamada por/)).toHaveLength(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(10 * 60 * 1000);
    });
    expect(screen.queryByText(/Reclamada por/)).not.toBeInTheDocument();
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
  });

  it("si no cargan los reclamos, el tablero sigue funcionando", async () => {
    mocked.listActiveClaims.mockRejectedValue({
      code: "internal",
      message: "Error interno.",
      recoverable: true,
    });
    renderBoard();

    expect(
      await screen.findByRole("button", { name: /^#1 Login/ }),
    ).toBeInTheDocument();
    expect(
      await screen.findByText(/No se pudieron cargar los reclamos/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Reclamada por/)).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).toHaveTextContent("");
  });

  it("recarga los reclamos al recargar las historias tras mover", async () => {
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    renderBoard();
    const api = await screen.findByRole("button", { name: /^#2 API/ });
    await waitFor(() => {
      expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
    });
    mocked.listActiveClaims.mockResolvedValue([
      claimOf("s2", "2099-11-12T10:30:00Z"),
    ]);

    fireEvent.keyDown(api, { key: "ArrowUp", altKey: true });

    expect(
      await screen.findByText(/Reclamada por MCP \(reportado\): Jean Claude/),
    ).toBeInTheDocument();
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(2);
  });

  it("un aviso de un agente del proyecto recarga tarjetas, columna, bloqueo y reclamo", async () => {
    const user = userEvent.setup();
    renderBoard();
    await screen.findByRole("button", { name: /^#2 API/ });
    await waitFor(() => {
      expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
    });
    // Estado local que no debe perderse con la recarga.
    await user.selectOptions(screen.getByLabelText("Carriles"), "agent");
    await user.type(screen.getByLabelText("Buscar"), "n");

    // El agente reclamó #1, la movió (entrega), reportó un bloqueo y creó la subtarea #6.
    server = [
      ...server.map((s) =>
        s.id === "s1"
          ? { ...s, columnId: "doing", position: 1, blockerReason: "Sin red" }
          : s,
      ),
      card("s6", "todo", 2, { title: "Subtarea nueva", parentId: "s1" }),
    ];
    mocked.listActiveClaims.mockResolvedValue([
      claimOf("s1", "2099-11-12T10:30:00Z"),
    ]);
    await emitAgentChange({ projectId: "p1", storyIds: ["s1", "s6"] });

    expect(
      await screen.findByRole("button", { name: /^#6 Subtarea nueva/ }),
    ).toBeInTheDocument();
    const login = screen.getByRole("button", { name: /^#1 Login/ });
    expect(
      within(
        screen.getByRole("group", { name: /^En curso, carril .*Jean Claude/ }),
      ).getByRole("button", { name: /^#1 Login/ }),
    ).toBe(login);
    expect(screen.getByText("Bloqueada: Sin red")).toBeInTheDocument();
    expect(
      await screen.findByText(/Reclamada por MCP \(reportado\): Jean Claude/),
    ).toBeInTheDocument();
    expect(mocked.listStories).toHaveBeenCalledTimes(2);
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(2);
    // Filtros y carriles intactos; el tablero no pasó por «Cargando».
    expect(screen.getByLabelText("Carriles")).toHaveValue("agent");
    expect(screen.getByLabelText("Buscar")).toHaveValue("n");
    expect(screen.queryByText("Cargando tablero…")).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(
      "✓ Tablero actualizado con cambios de un agente.",
    );
  });

  it("una ráfaga de avisos da una sola recarga y un solo mensaje", async () => {
    renderBoard();
    await screen.findByRole("button", { name: /^#2 API/ });
    await waitFor(() => {
      expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
    });
    const status = screen.getByRole("status");
    const announced: string[] = [];
    const observer = new MutationObserver(() => {
      announced.push(status.textContent);
    });
    observer.observe(status, {
      childList: true,
      characterData: true,
      subtree: true,
    });

    await emitAgentChange(
      // 8 avisos separados por 15 ms: todos dentro de una ventana de agrupación (300 ms).
      Array.from({ length: 8 }, (_, i) => ({
        projectId: "p1",
        storyIds: [`s${String((i % 4) + 1)}`],
      })),
      { gapMs: 15 },
    );

    await waitFor(() => {
      expect(mocked.listStories).toHaveBeenCalledTimes(2);
    });
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(2);
    observer.disconnect();
    expect(
      announced.filter((t) => t.includes("cambios de un agente")),
    ).toHaveLength(1);
  });

  it("ignora los avisos de agentes de otro proyecto", async () => {
    renderBoard();
    await screen.findByRole("button", { name: /^#2 API/ });
    await waitFor(() => {
      expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
    });

    await emitAgentChange({ projectId: "p2", storyIds: ["s1"] });

    // Da tiempo a que una recarga indebida llegara a pedirse.
    await act(async () => {
      await Promise.resolve();
    });
    expect(mocked.listStories).toHaveBeenCalledTimes(1);
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(1);
  });

  it("si la tarjeta enfocada cambia de columna por un agente, conserva el foco", async () => {
    renderBoard();
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    login.focus();

    server = server.map((s) =>
      s.id === "s1" ? { ...s, columnId: "doing", position: 1 } : s,
    );
    await emitAgentChange({ projectId: "p1", storyIds: ["s1"] });

    await waitFor(() => {
      expect(cardIn("En curso", 1)).toHaveFocus();
    });
  });

  it("un aviso durante un movimiento espera a que termine para recargar", async () => {
    let fail: (error: unknown) => void = () => undefined;
    // El movimiento falla sin recargar (p. ej. WIP): solo recarga el aviso pendiente.
    mocked.moveStory.mockImplementation(
      () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    );
    renderBoard();
    const api = await screen.findByRole("button", { name: /^#2 API/ });
    fireEvent.keyDown(api, { key: "ArrowUp", altKey: true });
    await waitFor(() => {
      expect(mocked.moveStory).toHaveBeenCalled();
    });

    await emitAgentChange({ projectId: "p1", storyIds: ["s3"] });
    // La vista optimista sigue: #2 ya arriba, sin recargar todavía.
    expect(mocked.listStories).toHaveBeenCalledTimes(1);
    const first = within(screen.getByRole("group", { name: "Por hacer" }))
      .getAllByRole("button", { name: /^#\d+ / })
      .at(0);
    expect(first).toHaveAccessibleName(/^#2 API/);

    await act(async () => {
      fail({
        code: "wip_limit_exceeded",
        message: "La columna está llena.",
        recoverable: true,
      });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(mocked.listStories).toHaveBeenCalledTimes(2);
    });
    expect(mocked.listActiveClaims).toHaveBeenCalledTimes(2);
    // El error del movimiento no queda tapado por el aviso del agente.
    expect(screen.getByRole("alert")).toHaveTextContent(
      "La columna está llena.",
    );
  });

  it("filtra por texto y por épica, y agrupa en carriles", async () => {
    const user = userEvent.setup();
    renderBoard();
    await screen.findByRole("button", { name: /^#1 Login/ });
    await user.type(screen.getByLabelText("Buscar"), "api");
    expect(
      screen.queryByRole("button", { name: /^#1 Login/ }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^#2 API/ })).toBeInTheDocument();
    expect(screen.getByText(/Mostrando 1 de 4 tarjetas/)).toBeInTheDocument();
    await user.clear(screen.getByLabelText("Buscar"));

    await user.selectOptions(screen.getByLabelText("Épica"), "e1");
    expect(
      screen.queryByRole("button", { name: /^#2 API/ }),
    ).not.toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("Épica"), "");

    await user.selectOptions(screen.getByLabelText("Carriles"), "epic");
    expect(
      screen.getByRole("group", { name: "Carril E-1 Acceso" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("group", { name: "Carril Sin épica" }),
    ).toBeInTheDocument();
    expect(
      within(
        screen.getByRole("group", { name: "Por hacer, carril E-1 Acceso" }),
      ).getByRole("button", { name: /^#1 Login/ }),
    ).toBeInTheDocument();
  });

  it("mueve con Alt+flecha, guarda de forma atómica y mantiene el foco", async () => {
    const user = userEvent.setup();
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    renderBoard();
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    login.focus();
    await user.keyboard("{Alt>}{ArrowRight}{/Alt}");

    expect(mocked.moveStory).toHaveBeenCalledWith({
      projectId: "p1",
      id: "s1",
      expectedRevision: 1,
      toColumnId: "doing",
      toIndex: 1,
    });
    expect(
      await screen.findByText(/#1 movida a «En curso», posición 2/),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(cardIn("En curso", 1)).toHaveFocus();
    });
    expect(queryCardIn("Por hacer", 1)).not.toBeInTheDocument();
    // La lista se recarga tras guardar.
    expect(mocked.listStories).toHaveBeenCalledTimes(2);

    // Botón visible alternativo: subir una posición.
    await user.click(
      screen.getByRole("button", { name: "Mover #1 una posición arriba" }),
    );
    expect(mocked.moveStory).toHaveBeenLastCalledWith(
      expect.objectContaining({ id: "s1", toColumnId: "doing", toIndex: 0 }),
    );
  });

  it("revierte el movimiento optimista si se supera el WIP", async () => {
    const user = userEvent.setup();
    let reject: (reason: unknown) => void = () => undefined;
    mocked.moveStory.mockImplementation(
      () =>
        new Promise((_, fail) => {
          reject = fail;
        }),
    );
    renderBoard();
    (await screen.findByRole("button", { name: /^#2 API/ })).focus();
    await user.keyboard("{Alt>}{ArrowRight}{/Alt}");
    // Vista optimista: ya está en la columna destino mientras se guarda.
    expect(cardIn("En curso", 2)).toBeInTheDocument();

    reject({
      code: "wip_limit_exceeded",
      message: "La columna «En curso» alcanzó su límite WIP (2).",
      recoverable: true,
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "No se movió #2: La columna «En curso» alcanzó su límite WIP (2).",
    );
    expect(cardIn("Por hacer", 2)).toBeInTheDocument();
    expect(queryCardIn("En curso", 2)).not.toBeInTheDocument();
    // El foco vuelve a la tarjeta en su sitio original.
    await waitFor(() => {
      expect(cardIn("Por hacer", 2)).toHaveFocus();
    });
  });

  it("ante un conflicto revierte y recarga el tablero", async () => {
    const user = userEvent.setup();
    mocked.moveStory.mockRejectedValue({
      code: "conflict",
      message: "Otra edición cambió estos datos.",
      recoverable: true,
    });
    renderBoard();
    (await screen.findByRole("button", { name: /^#1 Login/ })).focus();
    await user.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Se recargó el tablero",
    );
    expect(mocked.listStories).toHaveBeenCalledTimes(2);
    expect(mocked.listColumns).toHaveBeenCalledTimes(2);
    const todo = within(screen.getByRole("group", { name: "Por hacer" }));
    expect(
      todo.getAllByRole("button", { name: /^#\d/ }).map((b) => b.textContent),
    ).toEqual(["#1 Login", "#2 API"]);
  });

  it("arrastra y suelta antes de otra tarjeta", async () => {
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    renderBoard();
    const api = (
      await screen.findByRole("button", { name: /^#2 API/ })
    ).closest("li");
    const pantalla = cardIn("En curso", 3).closest("li");
    if (!api || !pantalla) throw new Error("sin tarjetas");
    const dataTransfer = { setData: vi.fn(), effectAllowed: "" };
    fireEvent.dragStart(api, { dataTransfer });
    fireEvent.dragOver(pantalla, { dataTransfer });
    expect(pantalla).toHaveClass("card--drop-before");
    fireEvent.drop(pantalla, { dataTransfer });
    expect(mocked.moveStory).toHaveBeenCalledWith(
      expect.objectContaining({ id: "s2", toColumnId: "doing", toIndex: 0 }),
    );
    await waitFor(() => {
      expect(cardIn("En curso", 2)).toBeInTheDocument();
    });
  });

  it("soltar una tarjeta sobre sí misma no la mueve", async () => {
    renderBoard();
    const login = (
      await screen.findByRole("button", { name: /^#1 Login/ })
    ).closest("li");
    if (!login) throw new Error("sin tarjeta");
    const dataTransfer = { setData: vi.fn(), effectAllowed: "" };
    fireEvent.dragStart(login, { dataTransfer });
    fireEvent.dragOver(login, { dataTransfer });
    fireEvent.drop(login, { dataTransfer });
    expect(mocked.moveStory).not.toHaveBeenCalled();
    expect(cardIn("Por hacer", 1)).toBeInTheDocument();
  });

  it("soltar en «hecho» abre la aceptación; cancelar deja la tarjeta", async () => {
    const user = userEvent.setup();
    const detail = {
      id: "s3",
      projectId: "p1",
      number: 3,
      columnId: "doing",
      position: 0,
      title: "Pantalla",
      description: "",
      priority: "medium",
      archivedAt: null,
      acceptedAt: null,
      criteria: [{ id: "c1", number: 1, text: "Se ve bien" }],
      revision: 4,
      createdAt: "2026-11-01T00:00:00Z",
      updatedAt: "2026-11-01T00:00:00Z",
    } as StoryDetail;
    mocked.getStory.mockResolvedValue(detail);
    renderBoard();
    (await screen.findByRole("button", { name: /^#3 Pantalla/ })).focus();
    await user.keyboard("{Alt>}{ArrowRight}{/Alt}");

    const dialog = await screen.findByRole("dialog", {
      name: "Aceptar #3 Pantalla",
    }); // El foco queda dentro del diálogo modal, no en la tarjeta de detrás.
    await waitFor(() => {
      expect(dialog.contains(document.activeElement)).toBe(true);
    });

    expect(mocked.moveStory).not.toHaveBeenCalled();
    expect(cardIn("En curso", 3)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(cardIn("En curso", 3)).toHaveFocus();

    // Ahora sí: marcar el criterio y aceptar.
    mocked.acceptStory.mockImplementation(() => {
      server = server.map((s) =>
        s.id === "s3"
          ? {
              ...s,
              columnId: "done",
              position: 1,
              acceptedAt: "2026-11-10T00:00:00Z",
              revision: 5,
            }
          : s,
      );
      return Promise.resolve(onServer("s3"));
    });
    await user.keyboard("{Alt>}{ArrowRight}{/Alt}");
    const again = await screen.findByRole("dialog", {
      name: "Aceptar #3 Pantalla",
    });
    await user.click(within(again).getByRole("checkbox", { name: /CA-1/ }));
    await user.click(
      within(again).getByRole("button", { name: "Aceptar historia" }),
    );
    expect(mocked.acceptStory).toHaveBeenCalledWith({
      projectId: "p1",
      storyId: "s3",
      expectedRevision: 4,
      satisfiedCriteria: ["c1"],
      columnId: "done",
      toIndex: 1,
    });
    expect(
      await screen.findByText(/#3 aceptada y movida a «Hecho»/),
    ).toBeInTheDocument();
    // Ya está al final de «Hecho»: no hace falta otro movimiento.
    expect(mocked.moveStory).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(cardIn("Hecho", 3)).toHaveFocus();
    });
  });

  it("dibuja 300 tarjetas (medición, sin SLA)", async () => {
    server = Array.from({ length: 300 }, (_, i) =>
      card(
        `s${String(i + 1)}`,
        ["todo", "doing", "done"][i % 3] ?? "todo",
        Math.floor(i / 3),
        {
          title: `Carga ${String(i + 1)}`,
          acceptedAt: i % 3 === 2 ? "2026-11-01T00:00:00Z" : null,
        },
      ),
    );
    const started = performance.now();
    renderBoard();
    await screen.findByRole("button", { name: /^#300 Carga 300/ });
    const elapsed = performance.now() - started;
    expect(screen.getAllByRole("listitem")).toHaveLength(300);
    // Medición informativa (jsdom, no navegador real).
    console.info(
      `[medición] tablero con 300 tarjetas: ${elapsed.toFixed(0)} ms en jsdom`,
    );
  });
});

describe("Board: indicadores de intentos en marcha (HU-035)", () => {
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

  function floorRun(storyId: string, fields: Partial<FloorRun> = {}): FloorRun {
    return {
      runId: `r-${storyId}`,
      runNumber: 2,
      state: "running",
      storyId,
      storyNumber: Number(storyId.replace(/\D/g, "")),
      storyTitle: "Título",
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

  function floorOf(
    projectId: string,
    runs: FloorRun[],
    fields: Partial<BuildingFloor> = {},
  ): BuildingFloor {
    return {
      projectId,
      projectName: projectId,
      runs,
      runsTruncated: false,
      waitingApprovals: 0,
      pendingDeliveries: 0,
      lastActivityAt: null,
      ...fields,
    };
  }

  const building = (...runs: FloorRun[]) => ({
    floors: [
      // Otro proyecto con una historia del mismo id: no debe mezclarse.
      floorOf("p9", [floorRun("s4", { runNumber: 99 })]),
      floorOf("p1", runs),
    ],
  });

  function item(number: number): HTMLElement {
    const found = screen
      .getByRole("button", { name: new RegExp(`^#${String(number)} `) })
      .closest("li");
    if (!found) throw new Error("sin tarjeta");
    return found;
  }

  const strip = (number: number) => item(number).querySelector(".card__run");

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

  function emitActivity(): void {
    act(() => {
      for (const handler of activityHandlers)
        handler({ runId: "r-s1", storyId: "s1" });
    });
  }

  function emitRunChange(): void {
    act(() => {
      for (const handler of runHandlers)
        handler({ runIds: ["r-s1"], storyIds: ["s1"] });
    });
  }

  beforeEach(() => {
    activityHandlers.clear();
    mocked.onRunActivity.mockImplementation((handler) => {
      activityHandlers.add(handler);
      return Promise.resolve(() => {
        activityHandlers.delete(handler);
      });
    });
    mocked.listAgents.mockResolvedValue([
      teamAgent("a1", 1, "Ada"),
      teamAgent("a2", 2, "Beto"),
    ]);
  });

  it("la tarjeta con intento muestra participantes, estado e intento; las demás, nada", async () => {
    mocked.getBuilding.mockResolvedValue(
      building(
        floorRun("s1", {
          workingSubagentIds: ["a2", "ya-no-esta"],
          workingGenericSubagents: 2,
        }),
        floorRun("s2", {
          runNumber: 5,
          agentId: "borrado",
          agentNumber: 9,
          agentName: "Zoe",
        }),
      ),
    );
    const { container } = render(
      <Board projectId="p1" onOpenStory={vi.fn()} />,
    );
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    await waitFor(() => {
      expect(strip(1)).not.toBeNull();
    });

    // Coordinador del Equipo, un subagente del Equipo, y el resto contado.
    const first = strip(1);
    if (!first) throw new Error("sin franja");
    const sentence =
      "Intento #2 en ejecución: Ada (A-1) y 4 subagentes (Beto (A-2), 1 del Equipo, 2 genéricos). Coste estimado: no disponible (sin tope)";
    await within(item(1)).findByText(sentence);
    // Personajes de cuerpo entero sobre el suelo de la franja (HU-043), no avatares cuadrados.
    const scene = first.querySelector(".card__run-scene");
    expect(scene?.querySelectorAll(".character-sprite")).toHaveLength(2);
    expect(first.querySelector(".pixel-avatar")).toBeNull();
    expect(within(item(1)).queryByTestId("generic-figure")).toBeNull();
    expect(within(item(1)).getByText("Intento #2")).toBeInTheDocument();
    expect(within(item(1)).getByText("+3")).toBeInTheDocument();
    expect(within(item(1)).getByText("En ejecución")).toHaveClass(
      "badge",
      "badge--ok",
    );
    // La frase completa es texto accesible y se anuncia al enfocar la tarjeta, lo primero.
    expect(login).toHaveAccessibleDescription(
      expect.stringMatching(
        /^Intento #2 en ejecución: Ada \(A-1\) y 4 subagentes/,
      ),
    );
    expect(first.querySelector("[aria-hidden='true']")).toContainElement(
      within(item(1)).getByText("En ejecución"),
    );

    // Coordinador que no está en el Equipo: silueta, nunca el avatar de otro.
    const second = strip(2);
    if (!second) throw new Error("sin franja");
    expect(
      within(item(2)).getByText(
        "Intento #5 en ejecución: Zoe (A-9). Coste estimado: no disponible (sin tope)",
      ),
    ).toBeInTheDocument();
    expect(second.querySelector(".pixel-avatar")).toBeNull();
    expect(second.querySelectorAll(".character-sprite")).toHaveLength(1);
    expect(within(item(2)).getByTestId("generic-figure")).toHaveClass(
      "character-sprite--generic",
    );
    expect(within(item(2)).queryByText(/^\+/)).toBeNull();

    // Sin intento en marcha: ni franja ni personajes ni estados (tampoco los de otro proyecto).
    for (const number of [3, 4]) {
      expect(strip(number)).toBeNull();
      expect(item(number)).not.toHaveTextContent(/Intento #/);
      expect(
        item(number).querySelector(".pixel-avatar, .character-sprite"),
      ).toBeNull();
    }
    expect(screen.queryByText(/Intento #99/)).toBeNull();
    expect(container.querySelector("[style]")).toBeNull();
  });

  it("el estado sigue la regla del edificio: Cancelando > Espera permiso > Preparando > En ejecución", async () => {
    mocked.getBuilding.mockResolvedValue(
      building(
        floorRun("s1", {
          cancelRequested: true,
          waitingApproval: true,
          state: "preparing",
        }),
        floorRun("s2", { waitingApproval: true, state: "running" }),
        floorRun("s3", { state: "preparing" }),
        // El estado dice «esperando», pero ya no hay petición vigente: manda el booleano.
        floorRun("s4", { state: "waiting_approval", waitingApproval: false }),
      ),
    );
    renderBoard();
    await screen.findByRole("button", { name: /^#1 Login/ });
    await waitFor(() => {
      expect(strip(4)).not.toBeNull();
    });
    const badge = (number: number) =>
      item(number).querySelector(".card__run .badge");
    expect(badge(1)).toHaveTextContent("Cancelando");
    expect(badge(1)).not.toHaveClass("badge--ok");
    expect(badge(1)).not.toHaveClass("badge--warn");
    expect(badge(2)).toHaveTextContent("Espera permiso");
    expect(badge(2)).toHaveClass("badge--warn");
    expect(badge(3)).toHaveTextContent("Preparando");
    expect(badge(4)).toHaveTextContent("En ejecución");
    expect(
      within(item(1)).getByText(
        /^Intento #2 cancelando: Ada \(A-1\)\. Coste estimado/,
      ),
    ).toBeInTheDocument();
    expect(
      within(item(2)).getByText(
        /^Intento #2 espera permiso: Ada \(A-1\)\. Coste estimado/,
      ),
    ).toBeInTheDocument();
  });

  it("«Espera tu indicación» (HU-048): por debajo de cancelar y del permiso, por encima de «En ejecución»", async () => {
    mocked.getBuilding.mockResolvedValue(
      building(
        floorRun("s1", {
          state: "waiting_instruction",
          waitingInstruction: true,
        }),
        floorRun("s2", {
          state: "waiting_instruction",
          waitingInstruction: true,
          cancelRequested: true,
        }),
        floorRun("s3", { waitingInstruction: true, waitingApproval: true }),
        floorRun("s4"),
      ),
    );
    renderBoard();
    await screen.findByRole("button", { name: /^#1 Login/ });
    await waitFor(() => {
      expect(strip(4)).not.toBeNull();
    });
    const badge = (number: number) =>
      item(number).querySelector(".card__run .badge");
    expect(badge(1)).toHaveTextContent("Espera tu indicación");
    expect(badge(1)).toHaveClass("badge--warn");
    expect(badge(1)).not.toHaveClass("badge--ok");
    expect(badge(2)).toHaveTextContent("Cancelando");
    expect(badge(2)).not.toHaveClass("badge--warn");
    expect(badge(3)).toHaveTextContent("Espera permiso");
    expect(badge(4)).toHaveTextContent("En ejecución");
    // La frase completa lo dice y se anuncia al enfocar la tarjeta.
    expect(
      within(item(1)).getByText(
        /^Intento #2 espera tu indicación: Ada \(A-1\)\. Coste estimado/,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^#1 Login/ }),
    ).toHaveAccessibleDescription(/^Intento #2 espera tu indicación/);
    expect(item(1)).not.toHaveTextContent("En ejecución");
  });

  it("un aviso actualiza los indicadores sin recargar el tablero ni volver a montar las tarjetas", async () => {
    vi.useFakeTimers();
    mocked.getBuilding.mockResolvedValue(building(floorRun("s1")));
    renderBoard();
    await settle();
    expect(strip(1)).toHaveTextContent("En ejecución");
    const before = [1, 2, 3, 4].map(item);
    const buttons = before.map((li) => li.querySelector(".card__open"));
    const loads = {
      stories: mocked.listStories.mock.calls.length,
      columns: mocked.listColumns.mock.calls.length,
    };

    // Por `run-activity`: cambian los subagentes que trabajan.
    mocked.getBuilding.mockResolvedValue(
      building(floorRun("s1", { workingGenericSubagents: 3 })),
    );
    emitActivity();
    await advance(BUILDING_BATCH_MS);
    expect(within(item(1)).getByText("+3")).toBeInTheDocument();

    // Por `run-change`: el intento de #1 espera permiso y empieza otro en #2.
    mocked.getBuilding.mockResolvedValue(
      building(floorRun("s1", { waitingApproval: true }), floorRun("s2")),
    );
    emitRunChange();
    await advance(BUILDING_BATCH_MS);
    expect(strip(1)).toHaveTextContent("Espera permiso");
    expect(strip(2)).toHaveTextContent("En ejecución");

    // El intento termina: la franja desaparece.
    mocked.getBuilding.mockResolvedValue(building(floorRun("s2")));
    emitRunChange();
    await advance(BUILDING_BATCH_MS);
    expect(strip(1)).toBeNull();

    // El tablero no se recargó y las tarjetas son los mismos nodos.
    expect(mocked.listStories).toHaveBeenCalledTimes(loads.stories);
    expect(mocked.listColumns).toHaveBeenCalledTimes(loads.columns);
    [1, 2, 3, 4].forEach((number, index) => {
      expect(item(number)).toBe(before[index]);
      expect(item(number).querySelector(".card__open")).toBe(buttons[index]);
    });
  });

  it("una actualización de indicadores no interrumpe un arrastre en curso", async () => {
    vi.useFakeTimers();
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    mocked.getBuilding.mockResolvedValue(building(floorRun("s2")));
    renderBoard();
    await settle();
    const api = item(2);
    const pantalla = item(3);
    const dataTransfer = { setData: vi.fn(), effectAllowed: "" };
    fireEvent.dragStart(api, { dataTransfer });
    expect(api).toHaveClass("card--dragging");

    // Con la tarjeta en el aire cambian sus indicadores y los de la tarjeta de destino.
    mocked.getBuilding.mockResolvedValue(
      building(
        floorRun("s2", { waitingApproval: true, workingGenericSubagents: 1 }),
        floorRun("s3"),
      ),
    );
    emitActivity();
    await advance(BUILDING_BATCH_MS);
    expect(strip(2)).toHaveTextContent("Espera permiso");
    expect(strip(3)).toHaveTextContent("En ejecución");
    // Misma tarjeta, todavía en arrastre.
    expect(item(2)).toBe(api);
    expect(item(3)).toBe(pantalla);
    expect(api).toHaveClass("card--dragging");
    expect(mocked.moveStory).not.toHaveBeenCalled();

    fireEvent.dragOver(pantalla, { dataTransfer });
    expect(pantalla).toHaveClass("card--drop-before");
    fireEvent.drop(pantalla, { dataTransfer });
    expect(mocked.moveStory).toHaveBeenCalledWith(
      expect.objectContaining({ id: "s2", toColumnId: "doing", toIndex: 0 }),
    );
    await settle();
    expect(cardIn("En curso", 2)).toBeInTheDocument();
    // La tarjeta movida conserva su indicador.
    expect(strip(2)).toHaveTextContent("Espera permiso");
  });

  it("si no se pueden leer los intentos, el tablero funciona sin indicadores", async () => {
    mocked.getBuilding.mockRejectedValue(new Error("fallo"));
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    const { container } = render(
      <Board projectId="p1" onOpenStory={vi.fn()} />,
    );
    const api = await screen.findByRole("button", { name: /^#2 API/ });
    expect(
      await screen.findByText(
        /No se pudieron cargar los intentos en marcha: las tarjetas se muestran sin sus indicadores\./,
      ),
    ).toBeInTheDocument();
    expect(container.querySelector(".card__run")).toBeNull();
    // Ni un error que tape el tablero ni una alerta: las tarjetas siguen ahí y se mueven.
    expect(screen.getByRole("alert")).toBeEmptyDOMElement();
    expect(screen.getAllByRole("button", { name: /^#\d / })).toHaveLength(4);
    fireEvent.keyDown(api, { key: "ArrowRight", altKey: true });
    await waitFor(() => {
      expect(cardIn("En curso", 2)).toBeInTheDocument();
    });
    expect(mocked.moveStory).toHaveBeenCalledTimes(1);
  });

  it("si falla una relectura, conserva los indicadores y avisa de que pueden no estar al día", async () => {
    vi.useFakeTimers();
    mocked.getBuilding.mockResolvedValue(building(floorRun("s1")));
    renderBoard();
    await settle();
    mocked.getBuilding.mockRejectedValueOnce(new Error("fallo"));
    emitRunChange();
    await advance(BUILDING_BATCH_MS);
    expect(strip(1)).toHaveTextContent("En ejecución");
    expect(
      screen.getByText(
        /los indicadores de las tarjetas pueden no estar al día/,
      ),
    ).toBeInTheDocument();
  });

  it("un reclamo por MCP es «reportado», sin avatares ni estado; con un intento a la vez se ven los dos", async () => {
    mocked.listActiveClaims.mockResolvedValue([
      claimOf("s1", "2099-11-12T10:30:00Z"),
      claimOf("s2", "2099-11-12T10:30:00Z"),
    ]);
    mocked.getBuilding.mockResolvedValue(
      building(floorRun("s1", { waitingApproval: true })),
    );
    renderBoard();
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    await waitFor(() => {
      expect(strip(1)).not.toBeNull();
    });

    // Solo reclamo: rótulo «reportado» con el agente; nada que parezca un intento observado.
    const reported = await within(item(2)).findByText(
      /^Reclamada por MCP \(reportado\): Jean Claude · vence /,
    );
    expect(reported.querySelector("svg")).toBeNull();
    expect(strip(2)).toBeNull();
    expect(item(2)).not.toHaveTextContent(
      /Intento #|En ejecución|Espera permiso|Preparando|Cancelando/,
    );
    expect(
      item(2).querySelector(
        ".pixel-avatar, .character-sprite, [data-testid='generic-figure']",
      ),
    ).toBeNull();

    // Reclamo e intento a la vez: cada uno con su rótulo, en elementos distintos.
    const claim = within(item(1)).getByText(/^Reclamada por MCP \(reportado\)/);
    const run = strip(1);
    expect(run).toHaveTextContent("Intento #2");
    expect(run).toHaveTextContent("Espera permiso");
    expect(run).not.toContainElement(claim);
    expect(run).not.toHaveTextContent(/Reclamada|reportado/);
    expect(claim).not.toHaveTextContent(/Intento|Espera permiso/);
    expect(login).toHaveAccessibleDescription(
      expect.stringMatching(
        /^Intento #2 espera permiso: Ada \(A-1\).*Reclamada por MCP \(reportado\): Jean Claude/,
      ),
    );
  });

  it("avisa si hay más intentos en marcha de los que caben en la lectura", async () => {
    mocked.getBuilding.mockResolvedValue({
      floors: [floorOf("p1", [floorRun("s1")], { runsTruncated: true })],
    });
    renderBoard();
    expect(
      await screen.findByText(
        "Hay más intentos en marcha de los que se indican en las tarjetas.",
      ),
    ).toBeInTheDocument();
  });
  it("«Iniciar #N» (HU-049) solo en tarjetas sin intento en marcha y sin aceptar", async () => {
    mocked.getBuilding.mockResolvedValue(building(floorRun("s2")));
    renderBoard();
    expect(
      await screen.findByRole("button", { name: "Iniciar #1" }),
    ).toBeVisible();
    // #2 tiene un intento en marcha; #4 está aceptada.
    expect(screen.queryByRole("button", { name: "Iniciar #2" })).toBeNull();
    expect(screen.getByRole("button", { name: "Iniciar #3" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Iniciar #4" })).toBeNull();
    expect(
      screen.getByRole("button", { name: "Iniciar #1" }),
    ).toHaveAccessibleDescription(/No inicia nada por sí solo\./);
  });

  it("mientras no se sabe qué intentos hay en marcha, no se ofrece «Iniciar»", async () => {
    mocked.getBuilding.mockReturnValue(new Promise(() => undefined));
    renderBoard();
    await screen.findByRole("button", { name: /^#1 Login/ });
    expect(screen.queryByRole("button", { name: /^Iniciar #/ })).toBeNull();
  });

  it("«Iniciar» con clic o teclado abre la historia con la intención de empezar y no ejecuta nada", async () => {
    const user = userEvent.setup();
    const { onOpenStory } = renderBoard();
    const start = await screen.findByRole("button", { name: "Iniciar #1" });
    await user.click(start);
    expect(onOpenStory).toHaveBeenCalledTimes(1);
    expect(onOpenStory).toHaveBeenLastCalledWith("s1", { start: true });

    start.focus();
    await user.keyboard("{Enter}");
    await user.keyboard(" ");
    expect(onOpenStory).toHaveBeenCalledTimes(3);
    expect(onOpenStory).toHaveBeenNthCalledWith(2, "s1", { start: true });
    expect(onOpenStory).toHaveBeenNthCalledWith(3, "s1", { start: true });
    // Abrir la tarjeta sigue siendo la apertura normal, sin intención.
    await user.click(screen.getByRole("button", { name: /^#1 Login/ }));
    expect(onOpenStory).toHaveBeenLastCalledWith("s1");
    // El tablero no ejecuta nada: no llama a ningún comando de intentos ni mueve tarjetas.
    expect(mocked.moveStory).not.toHaveBeenCalled();
    expect(mocked.startNewRun).not.toHaveBeenCalled();
    expect(mocked.createRun).not.toHaveBeenCalled();
    expect(mocked.startRun).not.toHaveBeenCalled();
  });

  it("el botón «Iniciar» no impide arrastrar la tarjeta", async () => {
    mocked.moveStory.mockImplementation((input) => {
      server = applyMove(server, input.id, input.toColumnId, input.toIndex);
      return Promise.resolve(onServer(input.id));
    });
    renderBoard();
    const start = await screen.findByRole("button", { name: "Iniciar #2" });
    const api = start.closest("li");
    const pantalla = (
      await screen.findByRole("button", { name: /^#3 Pantalla/ })
    ).closest("li");
    if (!api || !pantalla) throw new Error("sin tarjetas");
    expect(api).toHaveAttribute("draggable", "true");
    const dataTransfer = { setData: vi.fn(), effectAllowed: "" };
    fireEvent.dragStart(api, { dataTransfer });
    fireEvent.dragOver(pantalla, { dataTransfer });
    fireEvent.drop(pantalla, { dataTransfer });
    expect(mocked.moveStory).toHaveBeenCalledWith(
      expect.objectContaining({ id: "s2", toColumnId: "doing", toIndex: 0 }),
    );
  });
});

describe("Board: coste estimado en la franja del intento (HU-038)", () => {
  const run = (usage: Partial<FloorRun["usage"]>, limit: number | null) =>
    ({
      runId: "r-s1",
      runNumber: 2,
      state: "running",
      storyId: "s1",
      storyNumber: 1,
      storyTitle: "Login",
      agentId: "a1",
      agentNumber: 1,
      agentName: "Jean Claude",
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
        ...usage,
      },
      costLimitUsdMicros: limit,
    }) satisfies FloorRun;
  const floors = (floorRun: FloorRun): { floors: BuildingFloor[] } => ({
    floors: [
      {
        projectId: "p1",
        projectName: "p1",
        runs: [floorRun],
        runsTruncated: false,
        waitingApprovals: 0,
        pendingDeliveries: 0,
        lastActivityAt: null,
      },
    ],
  });
  const strip = async () => {
    const login = await screen.findByRole("button", { name: /^#1 Login/ });
    await waitFor(() => {
      expect(login.closest("li")?.querySelector(".card__run")).not.toBeNull();
    });
    const found = login.closest("li")?.querySelector(".card__run");
    if (!found) throw new Error("sin franja");
    return { login, strip: found as HTMLElement };
  };

  it("con coste informado lo muestra, con su tope en el texto accesible", async () => {
    mocked.getBuilding.mockResolvedValue(
      floors(run({ costUsdMicros: 420_000 }, 2_500_000)),
    );
    renderBoard();
    const { login, strip: found } = await strip();
    expect(within(found).getByText(/^0,42 USD$/)).toBeInTheDocument();
    expect(login).toHaveAccessibleDescription(
      expect.stringMatching(/Coste estimado: 0,42 USD de 2,50 USD/),
    );
    expect(found).toHaveAttribute(
      "title",
      expect.stringMatching(/Coste estimado: 0,42 USD de 2,50 USD/),
    );
  });

  it("sin coste informado no alarga la tarjeta ni enseña un cero: «no disponible» va en el texto accesible", async () => {
    mocked.getBuilding.mockResolvedValue(floors(run({}, null)));
    renderBoard();
    const { login, strip: found } = await strip();
    expect(found.querySelector("[aria-hidden='true']")).not.toHaveTextContent(
      /USD|no disponible|\b0\b/,
    );
    expect(login).toHaveAccessibleDescription(
      expect.stringContaining("Coste estimado: no disponible (sin tope)"),
    );
  });

  it("un coste de cero informado sí es un cero", async () => {
    mocked.getBuilding.mockResolvedValue(
      floors(run({ costUsdMicros: 0 }, null)),
    );
    renderBoard();
    const { strip: found } = await strip();
    expect(within(found).getByText(/^0,00 USD$/)).toBeInTheDocument();
  });
});
