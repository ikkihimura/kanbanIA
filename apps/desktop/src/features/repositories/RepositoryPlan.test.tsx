import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ImportPreview } from "../../contracts/generated/ImportPreview";
import type { RepositoryAgentScan } from "../../contracts/generated/RepositoryAgentScan";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import type { RepositoryPlan } from "../../contracts/generated/RepositoryPlan";
import * as commands from "../../shared/ipc/commands";
import { RepositoriesSection } from "./RepositoriesSection";

vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  listRepositories: vi.fn(),
  linkRepository: vi.fn(),
  scanRepositoryAgents: vi.fn(),
  importRepositoryAgents: vi.fn(),
  previewRepositoryPlan: vi.fn(),
  applyRepositoryPlan: vi.fn(),
  exportRepositoryPlan: vi.fn(),
}));

const mocked = vi.mocked(commands);

const REPO: RepositoryLink = {
  id: "repo-1",
  projectId: "p-1",
  path: "/trabajo/tienda",
  name: "tienda",
  revision: 1,
  createdAt: "2026-12-05T10:00:00.000Z",
  updatedAt: "2026-12-05T10:00:00.000Z",
  status: "available",
};

const NO_PLAN: RepositoryPlan = {
  repositoryId: REPO.id,
  found: false,
  preview: null,
  foreignProject: false,
};

function preview(overrides: Partial<ImportPreview> = {}): ImportPreview {
  return {
    fingerprint: "huella-1",
    projectId: "p-1",
    projectName: "Tienda",
    projectExists: true,
    items: [
      {
        id: "s1",
        kind: "story",
        label: "#1 Login",
        action: "create",
        localLabel: null,
      },
      {
        id: "s2",
        kind: "story",
        label: "#2 API",
        action: "unchanged",
        localLabel: null,
      },
    ],
    warnings: [],
    ...overrides,
  };
}

function plan(
  previewOverrides: Partial<ImportPreview> = {},
  foreignProject = false,
): RepositoryPlan {
  return {
    repositoryId: REPO.id,
    found: true,
    preview: preview(previewOverrides),
    foreignProject,
  };
}

function scan(
  overrides: Partial<RepositoryAgentScan> = {},
): RepositoryAgentScan {
  return {
    repositoryId: REPO.id,
    candidates: [],
    truncated: false,
    skippedFiles: 0,
    complete: true,
    codexConfig: false,
    ...overrides,
  };
}

function renderSection() {
  return render(<RepositoriesSection projectId="p-1" />);
}

async function openFromRow() {
  renderSection();
  fireEvent.click(
    await screen.findByRole("button", { name: "Planificación…" }),
  );
  return screen.findByRole("dialog", { name: "Planificación de «tienda»" });
}

async function link() {
  fireEvent.change(await screen.findByLabelText("Carpeta del repositorio"), {
    target: { value: "/trabajo/tienda" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Vincular" }));
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.listRepositories.mockResolvedValue([REPO]);
  mocked.linkRepository.mockResolvedValue(REPO);
  mocked.scanRepositoryAgents.mockResolvedValue(scan());
  mocked.previewRepositoryPlan.mockResolvedValue(NO_PLAN);
});

describe("planificación del repositorio (HU-050)", () => {
  it("sin kanbania/ lo explica y exporta tras confirmar en línea", async () => {
    mocked.exportRepositoryPlan.mockResolvedValue({
      folderName: "kanbania",
      stories: 3,
      epics: 1,
    });
    const dialog = await openFromRow();
    expect(
      await within(dialog).findByText(
        /Este repositorio no tiene planificación/,
      ),
    ).toBeInTheDocument();
    expect(mocked.previewRepositoryPlan).toHaveBeenCalledWith({
      projectId: "p-1",
      repositoryId: "repo-1",
    });
    expect(dialog).toHaveTextContent("No hay sincronización automática");
    expect(
      within(dialog).queryByRole("button", { name: "Aplicar" }),
    ).toBeNull();

    fireEvent.click(
      within(dialog).getByRole("button", {
        name: "Exportar la planificación al repositorio",
      }),
    );
    expect(mocked.exportRepositoryPlan).not.toHaveBeenCalled();
    const confirm = within(dialog).getByRole("group", {
      name: "Confirmar exportación",
    });
    expect(confirm).toHaveTextContent("no se hace commit");
    const go = within(confirm).getByRole("button", { name: "Exportar" });
    expect(go).toHaveFocus();
    fireEvent.click(go);

    await waitFor(() => {
      expect(mocked.exportRepositoryPlan).toHaveBeenCalledWith({
        projectId: "p-1",
        repositoryId: "repo-1",
      });
    });
    expect(
      await within(dialog).findByText(
        "Planificación exportada en kanbania/ (3 historias, 1 épicas). No se ha hecho commit: revisa el cambio en Git.",
      ),
    ).toBeInTheDocument();
    // Se vuelve a leer tras exportar.
    expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(2);
  });

  it("la confirmación de exportar se puede cancelar y muestra el error del núcleo", async () => {
    mocked.previewRepositoryPlan.mockResolvedValue(plan());
    mocked.exportRepositoryPlan.mockRejectedValue({
      code: "validation",
      field: "repositoryId",
      message: "La carpeta kanbania/ del repositorio contiene archivos ajenos.",
      recoverable: true,
    });
    const dialog = await openFromRow();
    const open = await within(dialog).findByRole("button", {
      name: "Exportar al repositorio",
    });
    expect(open).toHaveAccessibleDescription(
      /si lo subes a un remoto público, quedan publicados los títulos, descripciones, criterios, nombres de los agentes asignados y motivos de bloqueo/,
    );
    fireEvent.click(open);
    const confirm = within(dialog).getByRole("group", {
      name: "Confirmar exportación",
    });
    expect(confirm).toHaveTextContent(
      "Se sustituirá el contenido de kanbania/ en «tienda» por la planificación actual de la app",
    );
    fireEvent.click(within(confirm).getByRole("button", { name: "Exportar" }));
    expect(await within(confirm).findByRole("alert")).toHaveTextContent(
      "contiene archivos ajenos",
    );
    fireEvent.click(within(confirm).getByRole("button", { name: "Cancelar" }));
    expect(
      within(dialog).queryByRole("group", { name: "Confirmar exportación" }),
    ).toBeNull();
    expect(
      within(dialog).getByRole("button", { name: "Exportar al repositorio" }),
    ).toHaveFocus();
  });

  it("con paquete muestra la vista previa, avisa de otro proyecto y aplica con la huella", async () => {
    mocked.previewRepositoryPlan
      .mockResolvedValueOnce(
        plan(
          {
            warnings: [
              "El paquete se exportó desde otro proyecto («Otra»): se importa en «Tienda».",
            ],
          },
          true,
        ),
      )
      .mockResolvedValue(
        plan({
          fingerprint: "huella-2",
          items: [
            {
              id: "s1",
              kind: "story",
              label: "#1 Login",
              action: "unchanged",
              localLabel: null,
            },
          ],
        }),
      );
    mocked.applyRepositoryPlan.mockResolvedValue({
      projectId: "p-1",
      created: 1,
      updated: 0,
      unchanged: 1,
      keptLocal: 0,
    });
    const dialog = await openFromRow();
    expect(
      await within(dialog).findByText("Importar en «Tienda»"),
    ).toBeInTheDocument();
    expect(dialog).toHaveTextContent(
      "Esta planificación se exportó desde otro proyecto",
    );
    expect(dialog).toHaveTextContent(
      "El paquete se exportó desde otro proyecto («Otra»)",
    );
    expect(dialog).toHaveTextContent(
      "1 cambio por aplicar. Se crea: 1 · Sin cambios: 1",
    );
    expect(dialog).toHaveTextContent(
      "Las asignaciones de agente no se importan desde un repositorio",
    );
    expect(mocked.applyRepositoryPlan).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Aplicar" }));
    await waitFor(() => {
      expect(mocked.applyRepositoryPlan).toHaveBeenCalledWith({
        projectId: "p-1",
        repositoryId: "repo-1",
        fingerprint: "huella-1",
        resolutions: [],
      });
    });
    expect(
      await within(dialog).findByText(
        "Planificación aplicada: 1 creadas, 0 actualizadas, 1 sin cambios, 0 conservadas.",
      ),
    ).toBeInTheDocument();
    // Relee: ahora todo coincide y no queda nada que aplicar.
    expect(
      await within(dialog).findByText("El repositorio y la app coinciden."),
    ).toBeInTheDocument();
    expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(2);
    expect(
      within(dialog).getByRole("button", { name: "Aplicar" }),
    ).toBeDisabled();
    expect(dialog).not.toHaveTextContent(
      "Esta planificación se exportó desde otro proyecto",
    );
  });

  it("los conflictos obligan a elegir y la elección se envía", async () => {
    mocked.previewRepositoryPlan.mockResolvedValue(
      plan({
        items: [
          {
            id: "s1",
            kind: "story",
            label: "#1 Login del repositorio",
            action: "conflict",
            localLabel: "#1 Login local",
          },
        ],
      }),
    );
    mocked.applyRepositoryPlan.mockResolvedValue({
      projectId: "p-1",
      created: 0,
      updated: 1,
      unchanged: 0,
      keptLocal: 0,
    });
    const dialog = await openFromRow();
    const apply = await within(dialog).findByRole("button", {
      name: "Aplicar",
    });
    expect(apply).toBeDisabled();
    expect(apply).toHaveAccessibleDescription(
      "Elige una opción en cada conflicto para poder aplicar.",
    );
    const group = within(dialog).getByRole("group", {
      name: /Conflicto en historia #1 Login del repositorio/,
    });
    fireEvent.click(within(group).getByLabelText(/Conservar la versión local/));
    expect(apply).toBeEnabled();
    fireEvent.click(apply);
    await waitFor(() => {
      expect(mocked.applyRepositoryPlan).toHaveBeenCalledWith(
        expect.objectContaining({
          resolutions: [{ id: "s1", choice: "local" }],
        }),
      );
    });
  });

  it("si la huella cambió, lo dice y vuelve a leer la vista previa", async () => {
    mocked.previewRepositoryPlan.mockResolvedValue(plan());
    mocked.applyRepositoryPlan.mockRejectedValue({
      code: "validation",
      field: "fingerprint",
      message: "El paquete o los datos cambiaron desde la vista previa.",
      recoverable: true,
    });
    const dialog = await openFromRow();
    fireEvent.click(
      await within(dialog).findByRole("button", { name: "Aplicar" }),
    );
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Se ha vuelto a leer: revisa los cambios y aplica de nuevo.",
    );
    await waitFor(() => {
      expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(2);
    });
  });

  it("muestra el error de lectura del núcleo", async () => {
    mocked.previewRepositoryPlan.mockRejectedValue({
      code: "validation",
      field: "repositoryId",
      message: "kanbania/ es un enlace: no se sigue.",
      recoverable: true,
    });
    const dialog = await openFromRow();
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "No se pudo leer la planificación: kanbania/ es un enlace: no se sigue.",
    );
  });

  it("Escape cierra el diálogo", async () => {
    const dialog = await openFromRow();
    await within(dialog).findByText(/Este repositorio no tiene planificación/);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("al vincular (HU-050 + HU-047)", () => {
  it("con paquete abre la planificación y, al cerrarla, los agentes", async () => {
    mocked.previewRepositoryPlan.mockResolvedValue(plan());
    mocked.scanRepositoryAgents.mockResolvedValue(scan({ codexConfig: true }));
    renderSection();
    await link();
    const planning = await screen.findByRole("dialog", {
      name: "Planificación de «tienda»",
    });
    // Usa la lectura hecha al vincular: no se vuelve a leer al abrir.
    expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(1);
    expect(
      within(planning).getByText("Importar en «Tienda»"),
    ).toBeInTheDocument();
    expect(mocked.applyRepositoryPlan).not.toHaveBeenCalled();

    fireEvent.click(within(planning).getByRole("button", { name: "Cerrar" }));
    expect(
      await screen.findByRole("dialog", { name: "Agentes de «tienda»" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("dialog", { name: "Planificación de «tienda»" }),
    ).toBeNull();
  });

  it("con paquete y sin agentes, al cerrar no abre nada más", async () => {
    mocked.previewRepositoryPlan.mockResolvedValue(plan());
    renderSection();
    await link();
    const planning = await screen.findByRole("dialog");
    fireEvent.click(within(planning).getByRole("button", { name: "Cerrar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("sin paquete ni agentes no abre nada", async () => {
    renderSection();
    await link();
    await waitFor(() => {
      expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(1);
    });
    await waitFor(() => {
      expect(mocked.scanRepositoryAgents).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("si la lectura de la planificación falla, no abre nada", async () => {
    mocked.previewRepositoryPlan.mockRejectedValue(new Error("disco"));
    renderSection();
    await link();
    await waitFor(() => {
      expect(mocked.previewRepositoryPlan).toHaveBeenCalledTimes(1);
    });
    await waitFor(() => {
      expect(mocked.scanRepositoryAgents).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
