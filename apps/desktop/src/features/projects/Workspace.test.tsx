import { render, screen, within } from "@testing-library/react";
import { useState } from "react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../contracts/generated/Project";
import * as commands from "../../shared/ipc/commands";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import { Workspace } from "./Workspace";

// Las secciones se sustituyen por marcadores: se prueba la navegación por pestañas, no cada
// sección (tienen sus propias pruebas).
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  openProject: vi.fn(),
  setUnsavedChanges: vi.fn(),
  getStory: vi.fn(),
}));

// Cada marcador tiene un campo que cuenta como borrador, como los formularios reales.
function section(name: string) {
  return function Section({
    onOpenStory,
  }: {
    onOpenStory?: (id: string) => void;
  }) {
    const [value, setValue] = useState("");
    useUnsavedChangesGuard(value !== "");
    return (
      <div>
        <input
          aria-label={`Borrador de ${name}`}
          value={value}
          onChange={(event) => {
            setValue(event.target.value);
          }}
        />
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
  };
}

vi.mock("../board/Board", () => ({
  Board: ({
    onOpenStory,
  }: {
    onOpenStory: (id: string, options?: { start?: boolean }) => void;
  }) => {
    const Section = section("tablero");
    return (
      <>
        <Section onOpenStory={onOpenStory} />
        <button
          type="button"
          onClick={() => {
            onOpenStory("s1", { start: true });
          }}
        >
          Iniciar desde el tablero
        </button>
      </>
    );
  },
}));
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
vi.mock("./ProjectList", () => ({
  ProjectList: () => <p>Lista de proyectos</p>,
}));
vi.mock("../team/TeamView", () => ({ TeamView: () => <p>Vista de equipo</p> }));
// La historia se abre en la pestaña «Mesa» (HU-032); el editor está en la pestaña «Historia».
vi.mock("../runs/StoryTable", () => ({
  StoryTable: ({
    storyId,
    startRequested,
  }: {
    storyId: string;
    startRequested?: boolean;
  }) => (
    <>
      <p>Mesa de {storyId}</p>
      {startRequested === true && <p>Formulario para empezar desplegado</p>}
    </>
  ),
}));
// La app arranca en el edificio (HU-034): desde ahí se entra al proyecto o a una historia.
vi.mock("../building/BuildingView", () => ({
  BuildingView: ({
    mode,
    onModeChange,
    onOpenProject,
    onOpenStory,
    onGoToProjects,
  }: {
    mode: string;
    onModeChange: (mode: "building" | "list") => void;
    onOpenProject: (projectId: string) => void;
    onOpenStory: (projectId: string, storyId: string) => void;
    onGoToProjects: () => void;
  }) => (
    <div>
      <p>Edificio en modo {mode}</p>
      <button
        type="button"
        onClick={() => {
          onModeChange("list");
        }}
      >
        Ver como lista
      </button>
      <button
        type="button"
        onClick={() => {
          onOpenProject("p1");
        }}
      >
        Entrar en la planta
      </button>
      <button
        type="button"
        onClick={() => {
          onOpenStory("p2", "s9");
        }}
      >
        Abrir la habitación
      </button>
      <button type="button" onClick={onGoToProjects}>
        Ir a Proyectos
      </button>
    </div>
  ),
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
  mocked.openProject.mockResolvedValue(project);
  mocked.setUnsavedChanges.mockResolvedValue(undefined);
  mocked.getStory.mockRejectedValue(new Error("sin historia"));
});

async function openSettings() {
  const user = userEvent.setup();
  render(<Workspace />);
  await user.click(screen.getByRole("button", { name: "Entrar en la planta" }));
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
    await user.click(screen.getByRole("tab", { name: "Historia" }));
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
    await user.click(screen.getByRole("tab", { name: "Historia" }));
    await user.click(screen.getByRole("button", { name: "Volver del editor" }));
    await user.click(screen.getByRole("tab", { name: "Configuración" }));
    expect(screen.getByRole("tab", { name: "Columnas" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByLabelText("Borrador de columnas")).toBeVisible();
  });
});

describe("Workspace: salir de la configuración con cambios sin guardar", () => {
  async function withDraft() {
    const user = await openSettings();
    await user.click(screen.getByRole("tab", { name: "Épicas" }));
    await user.type(screen.getByLabelText("Borrador de épicas"), "E-nueva");
    return user;
  }

  it("ir al tablero pregunta; «Seguir editando» conserva pestaña, borrador y foco", async () => {
    const user = await withDraft();
    screen.getByRole("tab", { name: "Configuración" }).focus();
    await user.keyboard("{ArrowLeft}");

    const dialog = screen.getByRole("alertdialog", {
      name: "Cambios sin guardar",
    });
    expect(dialog).toHaveTextContent(
      "Hay cambios sin guardar en la configuración del proyecto",
    );
    expect(
      within(dialog).getByRole("button", { name: "Seguir editando" }),
    ).toHaveFocus();

    await user.click(
      within(dialog).getByRole("button", { name: "Seguir editando" }),
    );
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("tab", { name: "Configuración" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByRole("tab", { name: "Configuración" })).toHaveFocus();
    expect(screen.getByLabelText("Borrador de épicas")).toHaveValue("E-nueva");
  });

  it("Escape también se queda; «Salir sin guardar» va al tablero", async () => {
    const user = await withDraft();
    await user.click(screen.getByRole("tab", { name: "Tablero" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByLabelText("Borrador de épicas")).toHaveValue("E-nueva");

    await user.click(screen.getByRole("tab", { name: "Tablero" }));
    await user.click(screen.getByRole("button", { name: "Salir sin guardar" }));
    expect(screen.getByRole("tab", { name: "Tablero" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    // Sin borrador ya no pregunta al volver.
    await user.click(screen.getByRole("tab", { name: "Configuración" }));
    await user.click(screen.getByRole("tab", { name: "Tablero" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("abrir una historia, volver a la lista o ir a Equipo también preguntan", async () => {
    const user = await withDraft();
    await user.click(screen.getByRole("tab", { name: "Historias" }));
    await user.click(
      screen.getByRole("button", { name: "Abrir historia desde historias" }),
    );
    expect(screen.getByRole("alertdialog")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Seguir editando" }));

    await user.click(screen.getByRole("button", { name: "← Proyectos" }));
    expect(screen.getByRole("alertdialog")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Seguir editando" }));

    await user.click(screen.getByRole("button", { name: "Equipo" }));
    expect(screen.getByRole("alertdialog")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Salir sin guardar" }));
    expect(screen.getByText("Vista de equipo")).toBeVisible();
  });

  it("sin borradores no pregunta", async () => {
    const user = await openSettings();
    await user.click(screen.getByRole("button", { name: "← Proyectos" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByText("Lista de proyectos")).toBeVisible();
  });
});

describe("Workspace: edificio (HU-034)", () => {
  const nav = () => screen.getByRole("navigation", { name: "Secciones" });
  const navItem = (name: string) => within(nav()).getByRole("button", { name });

  it("la app arranca en el edificio, sin abrir ningún proyecto", () => {
    render(<Workspace />);
    expect(screen.getByText("Edificio en modo building")).toBeVisible();
    expect(
      within(nav())
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Edificio", "Proyectos", "Equipo"]);
    expect(navItem("Edificio")).toHaveAttribute("aria-current", "page");
    expect(mocked.openProject).not.toHaveBeenCalled();
  });

  it("una planta abre su proyecto; «Edificio» vuelve", async () => {
    const user = userEvent.setup();
    render(<Workspace />);
    await user.click(
      screen.getByRole("button", { name: "Entrar en la planta" }),
    );
    expect(mocked.openProject).toHaveBeenCalledWith("p1");
    expect(await screen.findByRole("tab", { name: "Tablero" })).toBeVisible();
    expect(navItem("Proyectos")).toHaveAttribute("aria-current", "page");

    await user.click(navItem("Edificio"));
    expect(screen.getByText("Edificio en modo building")).toBeVisible();
  });

  it("una habitación abre la historia en su «Mesa»; «← Proyecto» lleva a su proyecto", async () => {
    const user = userEvent.setup();
    const other = { id: "p2", name: "Otro", revision: 1 } as unknown as Project;
    mocked.openProject.mockResolvedValue(other);
    render(<Workspace />);
    await user.click(
      screen.getByRole("button", { name: "Abrir la habitación" }),
    );
    expect(mocked.openProject).toHaveBeenCalledWith("p2");
    expect(await screen.findByText("Mesa de s9")).toBeVisible();
    expect(screen.getByRole("tab", { name: "Mesa" })).toHaveAttribute(
      "aria-selected",
      "true",
    );

    await user.click(screen.getByRole("button", { name: "← Proyecto" }));
    expect(await screen.findByRole("tab", { name: "Tablero" })).toBeVisible();
  });

  it("«Iniciar» del tablero (HU-049) abre la historia en «Mesa» con la intención de empezar; abrirla sin más, no", async () => {
    const user = userEvent.setup();
    render(<Workspace />);
    await user.click(
      screen.getByRole("button", { name: "Entrar en la planta" }),
    );
    await user.click(
      await screen.findByRole("button", { name: "Iniciar desde el tablero" }),
    );
    expect(await screen.findByText("Mesa de s1")).toBeVisible();
    expect(screen.getByRole("tab", { name: "Mesa" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(
      screen.getByText("Formulario para empezar desplegado"),
    ).toBeVisible();

    await user.click(screen.getByRole("button", { name: "← Proyecto" }));
    await user.click(
      await screen.findByRole("button", {
        name: "Abrir historia desde tablero",
      }),
    );
    expect(await screen.findByText("Mesa de s1")).toBeVisible();
    expect(screen.queryByText("Formulario para empezar desplegado")).toBeNull();
  });

  it("si el proyecto no se puede abrir, lo dice en la lista de proyectos", async () => {
    const user = userEvent.setup();
    mocked.openProject.mockRejectedValue(new Error("fallo"));
    render(<Workspace />);
    await user.click(
      screen.getByRole("button", { name: "Abrir la habitación" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /No se pudo abrir el proyecto/,
    );
    expect(screen.getByText("Lista de proyectos")).toBeVisible();
  });

  it("con cambios sin guardar, ir al edificio pregunta antes", async () => {
    const user = await openSettings();
    await user.click(screen.getByRole("tab", { name: "Épicas" }));
    await user.type(screen.getByLabelText("Borrador de épicas"), "E-nueva");

    await user.click(navItem("Edificio"));
    expect(
      screen.getByRole("alertdialog", { name: "Cambios sin guardar" }),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Seguir editando" }));
    expect(screen.getByLabelText("Borrador de épicas")).toHaveValue("E-nueva");

    await user.click(navItem("Edificio"));
    await user.click(screen.getByRole("button", { name: "Salir sin guardar" }));
    expect(screen.getByText("Edificio en modo building")).toBeVisible();
  });

  it("recuerda «Lista» al salir del edificio y volver; desde Equipo, «Proyectos» va a la lista", async () => {
    const user = userEvent.setup();
    render(<Workspace />);
    await user.click(screen.getByRole("button", { name: "Ver como lista" }));
    expect(screen.getByText("Edificio en modo list")).toBeVisible();

    await user.click(navItem("Equipo"));
    expect(screen.getByText("Vista de equipo")).toBeVisible();
    await user.click(navItem("Proyectos"));
    expect(screen.getByText("Lista de proyectos")).toBeVisible();
    await user.click(navItem("Edificio"));
    expect(screen.getByText("Edificio en modo list")).toBeVisible();
  });

  it("el edificio vacío lleva a «Proyectos»", async () => {
    const user = userEvent.setup();
    render(<Workspace />);
    await user.click(screen.getByRole("button", { name: "Ir a Proyectos" }));
    expect(screen.getByText("Lista de proyectos")).toBeVisible();
    expect(navItem("Proyectos")).toHaveAttribute("aria-current", "page");
  });
});
