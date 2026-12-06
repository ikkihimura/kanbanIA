// HU-033 dentro de la app: la conversación de un agente se pinta en la capa de diálogos, deja
// inerte el resto (también la cabecera) y queda por debajo de la confirmación de cierre.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RunDetail } from "../contracts/generated/RunDetail";
import type { RunSummary } from "../contracts/generated/RunSummary";
import * as commands from "../shared/ipc/commands";
import { App } from "./App";

vi.mock("../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getStorageStatus: vi.fn(),
  onConfirmClose: vi.fn(),
  discardAndClose: vi.fn(),
  listStoryRuns: vi.fn(),
  getRun: vi.fn(),
  getRunParticipants: vi.fn(),
  getRunConversation: vi.fn(),
  listAgents: vi.fn(),
  listActiveClaims: vi.fn(),
}));
// La mesa real en lugar de toda la navegación; los paneles de Sistema no importan aquí.
vi.mock("../features/projects/Workspace", async () => {
  const { StoryTable } = await import("../features/runs/StoryTable");
  return {
    Workspace: () => <StoryTable projectId="p1" storyId="s1" visible />,
  };
});
vi.mock("../features/storage-status/StoragePanel", () => ({
  StoragePanel: () => null,
}));
vi.mock("../features/backup/BackupPanel", () => ({ BackupPanel: () => null }));
vi.mock("../features/runs/RunSettingsPanel", () => ({
  RunSettingsPanel: () => null,
}));
vi.mock("../features/runs/RetentionPanel", () => ({
  RetentionPanel: () => null,
}));
vi.mock("../features/app-info/AppInfoPanel", () => ({
  AppInfoPanel: () => null,
}));

const mocked = vi.mocked(commands);
let requestClose: () => void = () => undefined;

const run = {
  id: "r1",
  projectId: "p1",
  storyId: "s1",
  number: 1,
  state: "completed",
  agentId: "a1",
  agentNumber: 1,
  agentName: "Ada",
  lastSequence: 3,
  startRequestedAt: null,
  cancelRequestedAt: null,
  waitingInstructionSince: null,
  endRequestedAt: null,
  turn: 1,
  costLimitUsdMicros: null,
  usage: {
    inputTokens: null,
    outputTokens: null,
    costUsdMicros: null,
    cachedInputTokens: null,
  },
} as unknown as RunSummary;

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getStorageStatus.mockResolvedValue({
    status: "ready",
  } as Awaited<ReturnType<typeof commands.getStorageStatus>>);
  mocked.onConfirmClose.mockImplementation((handler) => {
    requestClose = handler;
    return Promise.resolve(() => undefined);
  });
  mocked.listStoryRuns.mockResolvedValue([run]);
  mocked.getRun.mockResolvedValue({
    run,
    startRequest: null,
    outputRemovedAt: null,
  } as unknown as RunDetail);
  mocked.getRunParticipants.mockResolvedValue({
    participants: [
      {
        index: 0,
        declaredType: null,
        description: null,
        state: "finished",
        activity: null,
        activityKind: null,
        startedAtMs: 1,
        endedAtMs: 2,
        agentId: null,
      },
    ],
    overflow: false,
  });
  mocked.listAgents.mockResolvedValue([]);
  mocked.listActiveClaims.mockResolvedValue([]);
  mocked.getRunConversation.mockResolvedValue({
    entries: [],
    olderCursor: null,
    earlierDropped: false,
  });
});

async function openConversation() {
  const user = userEvent.setup();
  const view = render(<App />);
  const opener = await screen.findByRole("button", {
    name: "Ver conversación de Ada (A-1)",
  });
  await user.click(opener);
  const dialog = await screen.findByRole("dialog", {
    name: /Conversación de Ada/,
  });
  return { user, opener, dialog, container: view.container };
}

describe("App: conversación de un agente", () => {
  it("va en la capa de diálogos y deja inerte la app, cabecera incluida", async () => {
    const { user, opener, dialog, container } = await openConversation();
    const app = container.querySelector(".shell__app");
    const layer = container.querySelector(".shell__modals");
    if (app === null || layer === null) throw new Error("falta la estructura");

    expect(layer).toContainElement(dialog);
    expect(app).not.toContainElement(dialog);
    await waitFor(() => {
      expect(app).toHaveAttribute("inert");
    });
    // El engranaje de Sistema está dentro de la zona inerte: el foco no puede llegar a él.
    expect(app).toContainElement(
      screen.getByRole("button", { name: "Sistema", hidden: true }),
    );

    await user.click(within(dialog).getByRole("button", { name: "Cerrar" }));
    expect(screen.queryByRole("dialog", { name: /Conversación/ })).toBeNull();
    await waitFor(() => {
      expect(app).not.toHaveAttribute("inert");
    });
    await waitFor(() => {
      expect(opener).toHaveFocus();
    });
  });

  it("la confirmación de cierre queda por encima y Escape solo la cierra a ella", async () => {
    const { user, dialog } = await openConversation();
    act(() => {
      requestClose();
    });
    const confirm = screen.getByRole("alertdialog", {
      name: "Cambios sin guardar",
    });
    // Mismo `z-index`: gana la que va después en el documento.
    expect(
      dialog.compareDocumentPosition(confirm) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Seguir editando" }),
    ).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(dialog).toBeInTheDocument();

    // Ya sin confirmación, Escape vuelve a cerrar la conversación.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: /Conversación/ })).toBeNull();
  });

  it("con la confirmación abierta, Escape fuera de ella tampoco cierra la conversación", async () => {
    const { dialog } = await openConversation();
    act(() => {
      requestClose();
    });
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    act(() => {
      document.body.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
      );
    });
    expect(dialog).toBeInTheDocument();
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
  });
});
