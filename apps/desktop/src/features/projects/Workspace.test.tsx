import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../contracts/generated/Project";
import * as commands from "../../shared/ipc/commands";
import { Workspace } from "./Workspace";

// Las secciones se sustituyen por marcadores: se prueba la navegación por pestañas, no cada
// sección (tienen sus propias pruebas).
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getLastOpenedProject: vi.fn(),
  openProject: vi.fn(),
}));

function section(name: string) {
  return ({ onOpenStory }: { onOpenStory?: (id: string) => void }) => (
    <div>
      <input aria-label={`Borrador de ${name}`} />
      {onOpenStory && (
        <button
          type="button"
          onClick={() => {
            onOpenStory("s1");
          }}
        >
          Abrir historia desde {name}
        </button>
      )}
    </div>
  );
}

vi.mock("../board/Board", () => ({ Board: section("tablero") }));
vi.mock("../review/AttentionSection", () => ({
  AttentionSection: () => null,
}));
vi.mock("../stories/StoriesSection", () => ({
  StoriesSection: section("historias"),
}));
vi.mock("../epics/EpicsSection", () => ({ EpicsSection: section("épicas") }));
vi.mock("../columns/ColumnsSection", () => ({
  ColumnsSection: section("columnas"),
}));
vi.mock("../repositories/RepositoriesSection", () => ({
  RepositoriesSection: section("repositorios"),
}));
vi.mock("../portability/ExportSection", () => ({
  ExportSection: section("exportar"),
}));
vi.mock("../access/AgentAccessSection", () => ({
  AgentAccessSection: section("acceso"),
}));
vi.mock("../stories/StoryEditor", () => ({
  StoryEditor: ({ onBack }: { onBack: () => void }) => (
    <button
      type="button"
      onClick={() => {
        onBack();
      }}
    >
      Volver del editor
    </button>
  ),
}));

const mocked = vi.mocked(commands);
const project = {
  id: "p1",
  name: "Recetario",
  revision: 1,
} as unknown as Project;

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getLastOpenedProject.mockResolvedValue(project);
  mocked.openProject.mockResolvedValue(project);
});

async function openSettings() {
  const user = userEvent.setup();
  render(<Workspace />);
  await user.click(await screen.findByRole("tab", { name: "Configuración" }));
  return user;
}

describe("Workspace: configuración del proyecto", () => {
  it("divide la configuración en una pestaña por sección", async () => {
    await openSettings();
    const tablist = screen.getByRole("tablist", {
      name: "Configuración del proyecto",
    });
    expect(
      within(tablist)
        .getAllByRole("tab")
        .map((t) => t.textContent),
    ).toEqual([
      "Historias",
      "Épicas",
      "Columnas",
      "Repositorios",
      "Exportar",
      "Acceso de agentes",
    ]);
    expect(screen.getByLabelText("Borrador de historias")).toBeVisible();
    expect(screen.getByLabelText("Borrador de columnas")).not.toBeVisible();
  });

  it("un borrador sobrevive al cambiar de subpestaña", async () => {
    const user = await openSettings();
    await user.click(screen.getByRole("tab", { name: "Épicas" }));
    await user.type(screen.getByLabelText("Borrador de épicas"), "E-nueva");
    await user.click(screen.getByRole("tab", { name: "Repositorios" }));
    expect(screen.getByLabelText("Borrador de repositorios")).toBeVisible();
    await user.click(screen.getByRole("tab", { name: "Épicas" }));
    expect(screen.getByLabelText("Borrador de épicas")).toHaveValue("E-nueva");
  });

  it("al abrir una historia y volver, sigue en la misma subpestaña", async () => {
    const user = await openSettings();
    await user.click(screen.getByRole("tab", { name: "Historias" }));
    await user.click(screen.getByRole("tab", { name: "Columnas" }));
    await user.click(screen.getByRole("tab", { name: "Historias" }));
    await user.click(
      screen.getByRole("button", { name: "Abrir historia desde historias" }),
    );
    await user.click(screen.getByRole("button", { name: "Volver del editor" }));
    expect(screen.getByRole("tab", { name: "Configuración" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByRole("tab", { name: "Historias" })).toHaveAttribute(
      "aria-selected",
      "true",
    );

    await user.click(screen.getByRole("tab", { name: "Columnas" }));
    await user.click(screen.getByRole("tab", { name: "Tablero" }));
    await user.click(
      screen.getByRole("button", { name: "Abrir historia desde tablero" }),
    );
    await user.click(screen.getByRole("button", { name: "Volver del editor" }));
    await user.click(screen.getByRole("tab", { name: "Configuración" }));
    expect(screen.getByRole("tab", { name: "Columnas" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByLabelText("Borrador de columnas")).toBeVisible();
  });
});
