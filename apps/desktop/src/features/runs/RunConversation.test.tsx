// HU-033: conversación de solo lectura de un participante, abierta desde su asiento en la mesa.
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
import type { RunActivityChange } from "../../contracts/generated/RunActivityChange";
import type { RunChange } from "../../contracts/generated/RunChange";
import type { RunConversationEntry } from "../../contracts/generated/RunConversationEntry";
import type { RunConversationPage } from "../../contracts/generated/RunConversationPage";
import type { RunDetail } from "../../contracts/generated/RunDetail";
import type { RunParticipant } from "../../contracts/generated/RunParticipant";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import * as commands from "../../shared/ipc/commands";
import type * as markdownPreview from "../../shared/ui/MarkdownPreview";
import { MAX_LOADED_ENTRIES } from "./RunConversationDialog";
import { OUTPUT_POLL_MS } from "./RunOutputPanel";
import { StoryTable } from "./StoryTable";
import { RUN_ACTIVITY_BATCH_MS } from "./useRunActivity";
import { RUN_CHANGE_BATCH_MS } from "./useRunChanges";

// Solo se simulan las llamadas IPC; errores y helpers son los reales.
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  listStoryRuns: vi.fn(),
  getRun: vi.fn(),
  getRunParticipants: vi.fn(),
  getRunConversation: vi.fn(),
  listAgents: vi.fn(),
  listActiveClaims: vi.fn(),
  onRunActivity: vi.fn(),
  onRunChange: vi.fn(),
}));

// El Markdown real, con un espía de renders (para comprobar que una relectura no vuelve a
// analizar los mensajes ya mostrados) y un texto que hace fallar el render.
const markdownRenders = vi.hoisted(() => vi.fn<(source: string) => void>());
vi.mock("../../shared/ui/MarkdownPreview", async (importOriginal) => {
  const actual = await importOriginal<typeof markdownPreview>();
  return {
    ...actual,
    MarkdownPreview: (props: { source: string; variant?: "chat" }) => {
      markdownRenders(props.source);
      if (props.source === "LANZA") throw new Error("render imposible");
      return <actual.MarkdownPreview {...props} />;
    },
  };
});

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

function entry(
  cursor: string,
  fields: Partial<RunConversationEntry> = {},
): RunConversationEntry {
  return {
    cursor,
    atMs: Date.UTC(2026, 10, 30, 10, 0, 0),
    kind: "message",
    text: `Texto ${cursor}`,
    cut: false,
    instruction: null,
    ...fields,
  };
}

function page(
  entries: RunConversationEntry[],
  fields: Partial<RunConversationPage> = {},
): RunConversationPage {
  return { entries, olderCursor: null, earlierDropped: false, ...fields };
}

function setup(
  options: {
    runs?: RunSummary[];
    outputRemovedAt?: string | null;
    participants?: RunParticipant[];
    claims?: boolean;
  } = {},
) {
  const runs = options.runs ?? [summary()];
  mocked.listStoryRuns.mockResolvedValue(runs);
  mocked.getRun.mockImplementation((_project, runId) => {
    const run = runs.find((r) => r.id === runId);
    if (!run) return Promise.reject(new Error("no existe"));
    return Promise.resolve({
      run,
      startRequest: {
        repositoryId: "g1",
        executor: { kind: "claudeAcp" },
        requestedAt: "2026-11-30T10:00:00Z",
        dispatchedAt: "2026-11-30T10:00:01Z",
        voidedAt: null,
      },
      outputRemovedAt: options.outputRemovedAt ?? null,
      instructions: [],
    } as unknown as RunDetail);
  });
  mocked.getRunParticipants.mockResolvedValue({
    participants: options.participants ?? [
      participant(0),
      participant(1, { agentId: "a2" }),
    ],
    overflow: false,
  });
  mocked.listActiveClaims.mockResolvedValue(
    options.claims
      ? [
          {
            claimId: "c1",
            storyId: "s1",
            storyNumber: 7,
            owner: { agentId: "a4", agentNumber: 4, agentName: "Dora" },
            claimedAt: "2026-11-30T10:00:00Z",
            expiresAt: "2999-01-01T00:00:00Z",
            renewedAt: null,
          },
        ]
      : [],
  );
  return render(<StoryTable projectId="p1" storyId="s1" visible />);
}

const OPEN_ADA = "Ver conversación de Ada (A-1)";
const OPEN_BETO = "Ver conversación de Beto (A-2)";

async function openConversation(name = OPEN_ADA) {
  const user = userEvent.setup();
  const opener = await screen.findByRole("button", { name });
  await user.click(opener);
  const dialog = await screen.findByRole("dialog");
  return { user, opener, dialog };
}

/** Textos de las líneas de la conversación, en el orden en que se muestran. */
function shownLines(dialog: HTMLElement): string[] {
  return within(dialog)
    .getAllByRole("listitem")
    .map((item) => item.textContent);
}

beforeEach(() => {
  vi.clearAllMocks();
  activityHandlers.clear();
  changeHandlers.clear();
  mocked.listAgents.mockResolvedValue([
    teamAgent("a1", 1, "Ada"),
    teamAgent("a2", 2, "Beto"),
    teamAgent("a4", 4, "Dora"),
  ]);
  mocked.getRunConversation.mockResolvedValue(page([]));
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

function emitActivity(runId: string): void {
  act(() => {
    for (const handler of activityHandlers) handler({ runId, storyId: "s1" });
  });
}

describe("Conversación: abrir desde la mesa", () => {
  it("el personaje abre un diálogo con su conversación, en orden y solo la suya", async () => {
    mocked.getRunConversation.mockResolvedValue(
      page([
        entry("c1", { kind: "thought", text: "" }),
        entry("c2", { kind: "message", text: "Voy a **leer** el archivo." }),
        entry("c3", { kind: "tool", text: "Read a.txt · read · completed" }),
        entry("c4", { kind: "plan", text: "1. Leer\n2. Escribir" }),
        entry("c5", {
          kind: "permission",
          text: "Write nota.md",
          cut: true,
        }),
      ]),
    );
    setup();
    const { dialog } = await openConversation();

    expect(dialog).toHaveAccessibleName(
      "Conversación de Ada (A-1) · Intento #1",
    );
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAccessibleDescription(/Solo lectura/);
    const note = within(dialog).getByText(/^Solo lectura\./);
    expect(note).toBeVisible();
    expect(note).toHaveTextContent(
      /mensajes, las herramientas y el plan son lo que el agente reporta, sin comprobar; las líneas «Permiso» incluyen la respuesta que registró la app\./,
    );
    // El coordinador no es un subagente: ni rótulo ni aviso de identidad declarada.
    expect(note).not.toHaveTextContent(/identidad/);
    // El coordinador es el participante 0; no se pide con cursor.
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(1);
    expect(mocked.getRunConversation).toHaveBeenCalledWith("p1", "r1", 0);

    const items = await within(dialog).findAllByRole("listitem");
    expect(items).toHaveLength(5);
    const lines = shownLines(dialog);
    expect(lines[0]).toMatch(/^\(pensando…\)/);
    expect(lines[1]).toMatch(/^Mensaje del agenteVoy a leer el archivo\./);
    expect(within(dialog).getByText("Mensaje del agente")).toBeVisible();
    expect(lines[2]).toMatch(/^Herramienta Read a\.txt · read · completed/);
    expect(lines[3]).toMatch(/^Plan1\. Leer\n2\. Escribir/);
    expect(lines[4]).toMatch(/^Permiso Write nota\.md\[cortada\]/);
    // El mensaje pasa por Markdown seguro.
    expect(within(dialog).getByText("leer").tagName).toBe("STRONG");
    expect(within(dialog).getByText(/marcadas «\[cortada\]»/)).toBeVisible();
    expect(
      within(dialog).getByText("Inicio de la conversación."),
    ).toBeVisible();
  });

  it("un subagente se pide con su índice", async () => {
    setup();
    const { dialog } = await openConversation(OPEN_BETO);
    // El nombre del Equipo es el que el subagente declara: el título dice que es un subagente.
    expect(dialog).toHaveAccessibleName(
      "Conversación de Beto (A-2) · Subagente 1 · Intento #1",
    );
    expect(dialog).toHaveAccessibleDescription(
      /La identidad de un subagente es la que él declara\./,
    );
    expect(mocked.getRunConversation).toHaveBeenCalledWith("p1", "r1", 1);
  });

  it("los personajes «Terminado» del último intento también se abren; no se relee", async () => {
    mocked.getRunConversation.mockResolvedValue(page([entry("c1")]));
    setup({ runs: [summary({ state: "completed" })] });
    const { dialog } = await openConversation();
    expect(await within(dialog).findByText("Texto c1")).toBeVisible();
    expect(within(dialog).queryByText(/Se actualiza sola/)).toBeNull();

    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(1);
  });

  it("un reclamo por MCP no tiene conversación", async () => {
    setup({ claims: true });
    const outside = await screen.findByRole("list", {
      name: "Agentes con reclamo",
    });
    expect(within(outside).getByText("Dora (A-4)")).toBeVisible();
    expect(within(outside).queryByRole("button")).toBeNull();
    // Los asientos de la mesa llegan por su cuenta: se esperan antes de contar.
    expect(
      await screen.findAllByRole("button", { name: /Ver conversación de/ }),
    ).toHaveLength(2);
    expect(within(outside).queryByRole("button")).toBeNull();
  });

  it("con el diálogo abierto, la mesa queda inerte", async () => {
    setup();
    const table = await screen.findByRole("region", { name: "Mesa" });
    expect(table).not.toHaveAttribute("inert");
    const { dialog, user } = await openConversation();
    expect(table).toHaveAttribute("inert");
    expect(table.contains(dialog)).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Cerrar" }));
    expect(table).not.toHaveAttribute("inert");
  });
});

describe("Conversación: contenido no confiable", () => {
  it("HTML, scripts, imágenes y enlaces del agente no crean elementos ni navegan", async () => {
    mocked.getRunConversation.mockResolvedValue(
      page([
        entry("c1", {
          kind: "message",
          text: 'Hola <script>window.x = 1</script><img src="x" onerror="alert(1)"> <b>fuerte</b> [pulsa aquí](https://evil.example/x) ![foto](https://evil.example/a.png)',
        }),
        entry("c2", {
          kind: "tool",
          text: "<img src=x onerror=alert(1)> <script>y()</script> · read · completed",
        }),
        entry("c3", { kind: "plan", text: "<iframe src='//evil'></iframe>" }),
        entry("c4", { kind: "permission", text: "<a href='//evil'>ok</a>" }),
        entry("c5", { kind: "thought", text: "<b>pienso</b>" }),
        entry("c6", {
          kind: "message",
          text: "# Kanban IA: sistema\n\n## Aprobado\n\n- [x] hecho\n- [ ] pendiente\n\nNota[^1].\n\n[^1]: Al pie.",
        }),
        entry("c7", {
          kind: "message",
          text: "Otra nota[^1].\n\n[^1]: Repetida.",
        }),
      ]),
    );
    const { container } = setup();
    const { dialog } = await openConversation();
    await within(dialog).findAllByRole("listitem");

    for (const scope of [dialog, container]) {
      expect(
        scope.querySelector("script, img, iframe, a, b, [onerror], [href]"),
      ).toBeNull();
    }
    expect(dialog.querySelector("[style]")).toBeNull();
    expect(within(dialog).queryByRole("link")).toBeNull();
    // El enlace se ve como texto con su destino; la imagen, solo como su descripción.
    expect(within(dialog).getByText("pulsa aquí")).toBeVisible();
    expect(
      within(dialog).getByText("(https://evil.example/x)", { exact: false }),
    ).toBeVisible();
    expect(within(dialog).getByText("[imagen: foto]")).toBeVisible();
    // Fuera de los mensajes, el texto se muestra tal cual.
    expect(
      within(dialog).getByText(
        "<img src=x onerror=alert(1)> <script>y()</script> · read · completed",
      ),
    ).toBeVisible();
    expect(
      within(dialog).getByText("<iframe src='//evil'></iframe>"),
    ).toBeVisible();
    expect(within(dialog).getByText("<a href='//evil'>ok</a>")).toBeVisible();
    expect(within(dialog).getByText("<b>pienso</b>")).toBeVisible();

    // Un mensaje no imita la estructura de la app: sus encabezados son párrafos en negrita…
    expect(within(dialog).getAllByRole("heading")).toHaveLength(1);
    expect(
      dialog.querySelector(".chat__list :is(h1, h2, h3, h4, h5, h6)"),
    ).toBeNull();
    expect(within(dialog).getByText("Kanban IA: sistema").tagName).toBe(
      "STRONG",
    );
    // …las listas de tareas son texto, sin casillas…
    expect(dialog.querySelector("input")).toBeNull();
    expect(within(dialog).queryByRole("checkbox")).toBeNull();
    expect(
      Array.from(dialog.querySelectorAll(".task-list-item")).map((item) =>
        item.textContent.trim(),
      ),
    ).toEqual(["[x] hecho", "[ ] pendiente"]);
    // …y las notas al pie no dejan ids (dos mensajes los repetirían) ni «Footnotes».
    expect(within(dialog).getByText("Al pie.", { exact: false })).toBeVisible();
    expect(dialog.querySelector(".chat__list [id]")).toBeNull();
    expect(within(dialog).queryByText("Footnotes")).toBeNull();
    expect(within(dialog).getAllByText("Notas al pie")).toHaveLength(2);
    // Cada burbuja lleva a la vista de quién es.
    expect(within(dialog).getAllByText("Mensaje del agente")).toHaveLength(3);
  });

  it("si el Markdown de un mensaje no se puede renderizar, cae a texto plano sin desmontar nada", async () => {
    const errors = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    mocked.getRunConversation.mockResolvedValue(
      page([entry("c1"), entry("c2", { text: "LANZA" }), entry("c3")]),
    );
    setup();
    const { dialog } = await openConversation();
    expect(await within(dialog).findByText("Texto c3")).toBeVisible();
    expect(within(dialog).getByText("Texto c1")).toBeVisible();
    const fallback = within(dialog).getByText("LANZA");
    expect(fallback).toBeVisible();
    expect(fallback).toHaveClass("markdown--plain");
    expect(screen.getByRole("region", { name: "Mesa" })).toBeInTheDocument();
    errors.mockRestore();
  });

  it("es de solo lectura: ningún campo de texto ni acción hacia el agente", async () => {
    mocked.getRunConversation.mockResolvedValue(
      page(
        [
          entry("c2"),
          entry("c3", { text: "- [ ] escribe aquí\n- [x] marca esto" }),
        ],
        { olderCursor: "c2" },
      ),
    );
    setup();
    const { dialog } = await openConversation();
    await within(dialog).findByText("Texto c2");
    await within(dialog).findByText(/escribe aquí/);
    expect(
      dialog.querySelector(
        "input, textarea, select, form, [contenteditable], [role='textbox']",
      ),
    ).toBeNull();
    expect(within(dialog).queryByRole("textbox")).toBeNull();
    expect(
      within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Cerrar", "Cargar anteriores"]);
  });
});

describe("Conversación: anteriores y en vivo", () => {
  it("«Cargar anteriores» pide con el cursor y antepone sin duplicar", async () => {
    mocked.getRunConversation.mockResolvedValueOnce(
      page([entry("c3"), entry("c4")], { olderCursor: "c3" }),
    );
    setup();
    const { dialog, user } = await openConversation();
    await within(dialog).findByText("Texto c3");
    expect(within(dialog).queryByText("Inicio de la conversación.")).toBeNull();

    mocked.getRunConversation.mockResolvedValueOnce(
      page([entry("c1"), entry("c2"), entry("c3")], { earlierDropped: true }),
    );
    await user.click(
      within(dialog).getByRole("button", { name: "Cargar anteriores" }),
    );
    expect(mocked.getRunConversation).toHaveBeenLastCalledWith(
      "p1",
      "r1",
      0,
      "c3",
    );
    await within(dialog).findByText("Texto c1");
    expect(
      within(dialog)
        .getAllByText(/^Texto c\d$/)
        .map((el) => el.textContent),
    ).toEqual(["Texto c1", "Texto c2", "Texto c3", "Texto c4"]);
    // No quedan más: el botón desaparece, se explica por qué y el foco no se pierde.
    expect(
      within(dialog).queryByRole("button", { name: "Cargar anteriores" }),
    ).toBeNull();
    expect(
      within(dialog).getByText(/La salida más antigua se descartó por tamaño/),
    ).toBeVisible();
    expect(
      within(dialog).getByRole("region", {
        name: "Líneas de la conversación de Ada (A-1)",
      }),
    ).toHaveFocus();
  });

  it("si falla la carga de anteriores, lo dice y se puede repetir", async () => {
    mocked.getRunConversation.mockResolvedValueOnce(
      page([entry("c3")], { olderCursor: "c3" }),
    );
    setup({ runs: [summary({ state: "completed" })] });
    const { dialog, user } = await openConversation();
    await within(dialog).findByText("Texto c3");

    mocked.getRunConversation.mockRejectedValueOnce(new Error("fallo"));
    await user.click(
      within(dialog).getByRole("button", { name: "Cargar anteriores" }),
    );
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      /No se pudieron leer las anteriores/,
    );
    expect(within(dialog).getByText("Texto c3")).toBeVisible();

    mocked.getRunConversation.mockResolvedValueOnce(page([entry("c2")]));
    await user.click(
      within(dialog).getByRole("button", { name: "Cargar anteriores" }),
    );
    expect(await within(dialog).findByText("Texto c2")).toBeVisible();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("un aviso run-activity añade las líneas nuevas sin duplicar ni reordenar", async () => {
    mocked.getRunConversation.mockResolvedValueOnce(
      page([entry("c1"), entry("c2")]),
    );
    setup();
    const { dialog } = await openConversation();
    await within(dialog).findByText("Texto c2");
    expect(within(dialog).getByText(/Se actualiza sola/)).toBeVisible();

    mocked.getRunConversation.mockResolvedValue(
      page([entry("c2"), entry("c3"), entry("c4")]),
    );
    emitActivity("otro");
    emitActivity("r1");
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    await within(dialog).findByText("Texto c4");
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(2);
    expect(mocked.getRunConversation).toHaveBeenLastCalledWith("p1", "r1", 0);
    expect(
      within(dialog)
        .getAllByText(/^Texto c\d$/)
        .map((el) => el.textContent),
    ).toEqual(["Texto c1", "Texto c2", "Texto c3", "Texto c4"]);
  });

  it("si lo nuevo no enlaza con lo cargado, muestra la página nueva y ofrece las anteriores", async () => {
    mocked.getRunConversation.mockResolvedValueOnce(page([entry("c1")]));
    setup();
    const { dialog } = await openConversation();
    await within(dialog).findByText("Texto c1");

    mocked.getRunConversation.mockResolvedValue(
      page([entry("c7"), entry("c8")], { olderCursor: "c7" }),
    );
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    await within(dialog).findByText("Texto c8");
    expect(within(dialog).queryByText("Texto c1")).toBeNull();
    expect(
      within(dialog).getByRole("button", { name: "Cargar anteriores" }),
    ).toBeVisible();
  });

  it("mientras corre se relee por intervalo; al terminar, una vez más y se detiene", async () => {
    vi.useFakeTimers();
    setup({ participants: [participant(0)] });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    fireEvent.click(screen.getByRole("button", { name: OPEN_ADA }));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS);
    });
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(2);

    // El intento termina: una última lectura recoge el final y no hay más.
    mocked.listStoryRuns.mockResolvedValue([
      summary({ state: "completed", lastSequence: 4 }),
    ]);
    act(() => {
      for (const handler of changeHandlers)
        handler({ runIds: ["r1"], storyIds: ["s1"] });
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(RUN_CHANGE_BATCH_MS + 10);
    });
    const afterEnd = mocked.getRunConversation.mock.calls.length;
    expect(afterEnd).toBeGreaterThanOrEqual(3);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(OUTPUT_POLL_MS * 3);
    });
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(afterEnd);

    // Al cerrar no queda ningún temporizador ni suscripción del diálogo.
    const listeners = activityHandlers.size;
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    expect(activityHandlers.size).toBe(listeners - 1);
  });

  it("si falla una relectura en vivo conserva lo leído y permite reintentar", async () => {
    mocked.getRunConversation.mockResolvedValueOnce(page([entry("c1")]));
    setup();
    const { dialog, user } = await openConversation();
    await within(dialog).findByText("Texto c1");

    mocked.getRunConversation.mockRejectedValueOnce(new Error("fallo"));
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      /No se pudieron leer las líneas nuevas/,
    );
    expect(within(dialog).getByText("Texto c1")).toBeVisible();

    mocked.getRunConversation.mockResolvedValue(
      page([entry("c1"), entry("c2")]),
    );
    await user.click(
      within(dialog).getByRole("button", { name: "Reintentar" }),
    );
    expect(await within(dialog).findByText("Texto c2")).toBeVisible();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });
});

describe("Conversación: sin contenido", () => {
  it("vacía: lo dice", async () => {
    setup();
    const { dialog } = await openConversation();
    expect(
      await within(dialog).findByText(
        "Todavía no hay nada de este participante.",
      ),
    ).toBeVisible();
    expect(within(dialog).queryByRole("listitem")).toBeNull();
  });

  it("salida eliminada por la limpieza: lo dice y no pide nada", async () => {
    setup({
      runs: [summary({ state: "completed" })],
      outputRemovedAt: "2026-11-29T09:30:00Z",
    });
    const { dialog } = await openConversation();
    expect(
      within(dialog).getByText(
        /La salida de este intento se eliminó al limpiar \(.*2026.*\)/,
      ),
    ).toBeVisible();
    expect(
      within(dialog).queryByText("Todavía no hay nada de este participante."),
    ).toBeNull();
    await sleep(0);
    expect(mocked.getRunConversation).not.toHaveBeenCalled();
  });

  it("error de lectura: alerta con reintento", async () => {
    mocked.getRunConversation.mockRejectedValueOnce(new Error("fallo"));
    setup();
    const { dialog, user } = await openConversation();
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      /No se pudo leer la conversación/,
    );
    mocked.getRunConversation.mockResolvedValue(page([entry("c1")]));
    await user.click(
      within(dialog).getByRole("button", { name: "Reintentar" }),
    );
    expect(await within(dialog).findByText("Texto c1")).toBeVisible();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });
});

describe("Conversación: foco y teclado", () => {
  it("al abrir el foco va al título; «Cerrar» lo devuelve al personaje", async () => {
    setup();
    const { dialog, opener, user } = await openConversation(OPEN_BETO);
    expect(
      within(dialog).getByRole("heading", {
        name: "Conversación de Beto (A-2) · Subagente 1 · Intento #1",
      }),
    ).toHaveFocus();
    await user.click(within(dialog).getByRole("button", { name: "Cerrar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => {
      expect(opener).toHaveFocus();
    });
  });

  it("Escape cierra y devuelve el foco al personaje", async () => {
    setup();
    const { opener, user } = await openConversation();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => {
      expect(opener).toHaveFocus();
    });
  });

  it("el tabulador no sale del diálogo", async () => {
    mocked.getRunConversation.mockResolvedValue(page([entry("c1")]));
    setup();
    const { dialog, user } = await openConversation();
    await within(dialog).findByText("Texto c1");
    const close = within(dialog).getByRole("button", { name: "Cerrar" });
    const region = within(dialog).getByRole("region");
    await user.tab();
    expect(close).toHaveFocus();
    await user.tab();
    expect(region).toHaveFocus();
    await user.tab();
    expect(close).toHaveFocus();
    await user.tab({ shift: true });
    expect(region).toHaveFocus();
  });

  it("si el intento cambió y el personaje ya no existe, el foco va al título de la mesa", async () => {
    setup({ participants: [participant(0)] });
    const { dialog, user } = await openConversation();

    // Mientras se lee, la historia pasa a otro intento: la mesa cambia de escena.
    const r2 = summary({ id: "r2", number: 2, state: "queued" });
    mocked.listStoryRuns.mockResolvedValue([
      summary({ state: "completed", lastSequence: 4 }),
      r2,
    ]);
    mocked.getRun.mockResolvedValue({
      run: r2,
      startRequest: null,
      outputRemovedAt: null,
    } as unknown as RunDetail);
    act(() => {
      for (const handler of changeHandlers)
        handler({ runIds: ["r2"], storyIds: ["s1"] });
    });
    await sleep(RUN_CHANGE_BATCH_MS + 50);
    await screen.findByText("El intento está en cola: nadie trabaja todavía.");
    // La conversación abierta sigue siendo la del intento #1.
    expect(dialog).toHaveAccessibleName(
      "Conversación de Ada (A-1) · Intento #1",
    );

    await user.click(within(dialog).getByRole("button", { name: "Cerrar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => {
      expect(screen.getByRole("heading", { name: "Mesa" })).toHaveFocus();
    });
  });
});

describe("Conversación: agente hablador", () => {
  const texts = (dialog: HTMLElement) =>
    within(dialog)
      .getAllByText(/^Texto c\d+$/)
      .map((el) => el.textContent);

  it("una relectura sin nada nuevo no vuelve a renderizar; con líneas nuevas, solo esas", async () => {
    mocked.getRunConversation.mockResolvedValue(
      page([entry("c1"), entry("c2")]),
    );
    setup();
    const { dialog } = await openConversation();
    await within(dialog).findByText("Texto c2");
    const before = within(dialog).getAllByRole("listitem");
    markdownRenders.mockClear();

    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(2);
    expect(markdownRenders).not.toHaveBeenCalled();

    mocked.getRunConversation.mockResolvedValue(
      page([entry("c1"), entry("c2"), entry("c3")]),
    );
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    await within(dialog).findByText("Texto c3");
    // Solo se analizó el mensaje nuevo; los anteriores conservan sus nodos.
    expect(markdownRenders.mock.calls).toEqual([["Texto c3"]]);
    const after = within(dialog).getAllByRole("listitem");
    expect(after[0]).toBe(before[0]);
    expect(after[1]).toBe(before[1]);
  });

  it("en memoria quedan como mucho 500 líneas: se sueltan las más viejas y se pueden volver a pedir", async () => {
    const many = (from: number, to: number) =>
      Array.from({ length: to - from + 1 }, (_, i) =>
        entry(`c${String(from + i)}`, { kind: "tool" }),
      );
    mocked.getRunConversation.mockResolvedValueOnce(page(many(1, 499)));
    setup();
    const { dialog, user } = await openConversation();
    await within(dialog).findByText("Texto c499");
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(499);
    expect(
      within(dialog).getByText("Inicio de la conversación."),
    ).toBeVisible();

    // Llegan 21 más: 520 en total, se conservan las 500 más recientes (c21…c520).
    mocked.getRunConversation.mockResolvedValue(page(many(480, 520)));
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    await within(dialog).findByText("Texto c520");
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(
      MAX_LOADED_ENTRIES,
    );
    expect(texts(dialog)[0]).toBe("Texto c21");
    expect(within(dialog).queryByText("Texto c20")).toBeNull();
    expect(within(dialog).queryByText("Inicio de la conversación.")).toBeNull();

    // Lo soltado se vuelve a pedir con el cursor de la primera línea conservada.
    mocked.getRunConversation.mockResolvedValueOnce(page(many(1, 20)));
    await user.click(
      within(dialog).getByRole("button", { name: "Cargar anteriores" }),
    );
    expect(mocked.getRunConversation).toHaveBeenLastCalledWith(
      "p1",
      "r1",
      0,
      "c21",
    );
    await within(dialog).findByText("Texto c1");
    // Sigue el tope: ahora se sueltan las más recientes y la conversación deja de seguir.
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(
      MAX_LOADED_ENTRIES,
    );
    expect(texts(dialog).at(-1)).toBe("Texto c500");
    expect(
      within(dialog).getByText(/las más recientes no están cargadas/),
    ).toBeVisible();
    const calls = mocked.getRunConversation.mock.calls.length;
    emitActivity("r1");
    await sleep(RUN_ACTIVITY_BATCH_MS + 50);
    expect(mocked.getRunConversation).toHaveBeenCalledTimes(calls);

    mocked.getRunConversation.mockResolvedValue(
      page(many(510, 525), { olderCursor: "c510" }),
    );
    await user.click(
      within(dialog).getByRole("button", { name: "Ir a lo más reciente" }),
    );
    await within(dialog).findByText("Texto c525");
    expect(texts(dialog)).toHaveLength(16);
    expect(
      within(dialog).queryByText(/las más recientes no están cargadas/),
    ).toBeNull();
  }, 20_000);
});

describe("Conversación: indicaciones de la persona (HU-048)", () => {
  it("una indicación se pinta como «Tú · Indicación #n», en texto plano y distinta de las del agente", async () => {
    mocked.getRunConversation.mockResolvedValue(
      page([
        entry("c1", { kind: "message", text: "Terminé el **primer** paso." }),
        entry("c2", {
          kind: "instruction",
          instruction: 2,
          text: "Ahora **revisa** <b>esto</b>\n# y sigue",
        }),
        entry("c3", { kind: "message", text: "De acuerdo." }),
      ]),
    );
    setup();
    const { dialog } = await openConversation();

    const items = await within(dialog).findAllByRole("listitem");
    expect(items).toHaveLength(3);
    const mine = items[1];
    if (!mine) throw new Error("falta la indicación");
    expect(within(mine).getByText("Tú · Indicación #2")).toBeVisible();
    expect(within(mine).queryByText("Mensaje del agente")).toBeNull();
    // Texto plano: ni Markdown ni HTML.
    expect(
      within(mine).getByText(/Ahora \*\*revisa\*\* <b>esto<\/b>\s+# y sigue/),
    ).toBeVisible();
    expect(mine.querySelector("strong, b, h1, h2, h3, h4, h5, h6")).toBeNull();
    // Distinta de las del agente también sin leer el rótulo.
    expect(mine).toHaveClass("chat__entry--instruction");
    expect(mine.querySelector(".chat__bubble--user")).not.toBeNull();
    expect(items[0]?.querySelector(".chat__bubble--user")).toBeNull();
    // El orden se conserva y los mensajes del agente siguen pasando por Markdown.
    expect(shownLines(dialog).map((line) => line.slice(0, 12))).toEqual([
      "Mensaje del ",
      "Tú · Indicac",
      "Mensaje del ",
    ]);
    expect(within(dialog).getByText("primer").tagName).toBe("STRONG");
  });

  it("con la sesión esperando una indicación, la conversación sigue pidiendo líneas nuevas", async () => {
    mocked.getRunConversation.mockResolvedValue(page([entry("c1")]));
    setup({
      runs: [
        summary({
          state: "waiting_instruction",
          waitingInstructionSince: "2026-12-05T10:00:00Z",
        }),
      ],
      participants: [participant(0, { state: "waiting_instruction" })],
    });
    const { dialog } = await openConversation();
    await within(dialog).findAllByRole("listitem");
    const reads = mocked.getRunConversation.mock.calls.length;

    mocked.getRunConversation.mockResolvedValue(
      page([
        entry("c1"),
        entry("c2", { kind: "instruction", instruction: 1, text: "Sigue" }),
      ]),
    );
    emitActivity("r1");
    expect(await within(dialog).findByText("Tú · Indicación #1")).toBeVisible();
    expect(mocked.getRunConversation.mock.calls.length).toBeGreaterThan(reads);
    // Fusión por cursor: la línea ya cargada no se duplica.
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(2);
  });
});
