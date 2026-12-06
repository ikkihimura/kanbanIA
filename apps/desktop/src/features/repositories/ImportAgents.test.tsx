import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../../contracts/generated/Agent";
import type { AgentCandidate } from "../../contracts/generated/AgentCandidate";
import type { RepositoryAgentScan } from "../../contracts/generated/RepositoryAgentScan";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import * as commands from "../../shared/ipc/commands";
import { RepositoriesSection } from "./RepositoriesSection";

vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  listRepositories: vi.fn(),
  linkRepository: vi.fn(),
  scanRepositoryAgents: vi.fn(),
  importRepositoryAgents: vi.fn(),
  previewRepositoryPlan: vi.fn(),
}));

const mocked = vi.mocked(commands);

const AVATAR = {
  head: 0,
  skin: 0,
  eyes: 0,
  mouth: 0,
  hair: 0,
  hairColor: 0,
  accessory: 0,
  background: 0,
};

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

function candidate(overrides: Partial<AgentCandidate> = {}): AgentCandidate {
  return {
    file: "revisor.md",
    name: "revisor",
    role: "Revisa cambios",
    roleTruncated: false,
    description: "Revisa cambios",
    instructions: "# Título\nRevisa **todo**.",
    avatar: AVATAR,
    contentHash: "hash-revisor",
    status: { kind: "ready" },
    ...overrides,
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

function agent(name: string): Agent {
  return {
    id: `id-${name}`,
    number: 1,
    name,
    role: "",
    provider: "Claude Code",
    model: "",
    capabilities: [],
    avatar: AVATAR,
    specialty: "",
    instructions: "",
    assignedStories: 0,
    revision: 1,
  };
}

function renderSection() {
  // Sin capa de modales (componente suelto), el diálogo cuelga del documento.
  return render(<RepositoriesSection projectId="p-1" />);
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
  // Sin planificación en el repositorio (HU-050): el flujo de agentes es el de HU-047.
  mocked.previewRepositoryPlan.mockResolvedValue({
    repositoryId: REPO.id,
    found: false,
    preview: null,
    foreignProject: false,
  });
});

describe("importar agentes del repositorio (HU-047)", () => {
  it("tras vincular, propone los agentes encontrados y no importa nada sin elegir", async () => {
    mocked.scanRepositoryAgents.mockResolvedValue(
      scan({
        candidates: [
          candidate(),
          candidate({
            file: "viejo.md",
            name: "viejo",
            contentHash: "hash-viejo",
            status: { kind: "exists", agentId: "a-9" },
          }),
          candidate({
            file: "roto.md",
            name: "roto",
            contentHash: "hash-roto",
            status: {
              kind: "invalid",
              reason: "Las instrucciones contienen algo con forma de secreto.",
            },
          }),
        ],
      }),
    );
    renderSection();
    await link();

    const dialog = await screen.findByRole("dialog", {
      name: "Agentes de «tienda»",
    });
    expect(mocked.scanRepositoryAgents).toHaveBeenCalledWith({
      projectId: "p-1",
      repositoryId: "repo-1",
    });
    expect(mocked.importRepositoryAgents).not.toHaveBeenCalled();

    const ready = within(dialog).getByRole("checkbox", { name: "revisor" });
    // Nada premarcado: la persona elige tras ver cada agente.
    expect(ready).not.toBeChecked();
    expect(ready).toBeEnabled();
    expect(ready).toHaveAccessibleDescription("Se puede importar");
    expect(
      within(dialog).getByRole("button", { name: "Importar 0 agentes" }),
    ).toBeDisabled();
    expect(dialog).toHaveTextContent(
      "25 caracteres en 2 líneas: léelas antes de importar",
    );
    const existing = within(dialog).getByRole("checkbox", { name: "viejo" });
    expect(existing).toBeDisabled();
    expect(existing).not.toBeChecked();
    expect(existing).toHaveAccessibleDescription("Ya está en el Equipo");
    const invalid = within(dialog).getByRole("checkbox", { name: "roto" });
    expect(invalid).toBeDisabled();
    expect(
      within(dialog).getByText(
        "Las instrucciones contienen algo con forma de secreto.",
      ),
    ).toBeInTheDocument();

    // Texto plano: el Markdown del repositorio no se interpreta.
    expect(dialog.querySelector("h1")).toBeNull();
    expect(dialog.querySelector("strong")).toBeNull();
    expect(dialog).toHaveTextContent("Revisa **todo**.");
  });

  it("importa solo lo marcado, con la huella de la vista previa, y resume el resultado", async () => {
    const two = scan({
      candidates: [
        candidate(),
        candidate({
          file: "probador.md",
          name: "probador",
          contentHash: "hash-probador",
        }),
        candidate({
          file: "docs.md",
          name: "docs",
          contentHash: "hash-docs",
        }),
      ],
    });
    mocked.scanRepositoryAgents.mockResolvedValue(two);
    mocked.importRepositoryAgents.mockResolvedValue({
      created: [agent("revisor")],
      skipped: [{ file: "docs.md", reason: "changed" }],
    });
    renderSection();
    await link();
    const dialog = await screen.findByRole("dialog");

    fireEvent.click(within(dialog).getByRole("checkbox", { name: "revisor" }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "docs" }));
    fireEvent.click(
      within(dialog).getByRole("button", { name: "Importar 2 agentes" }),
    );

    await waitFor(() => {
      expect(mocked.importRepositoryAgents).toHaveBeenCalledTimes(1);
    });
    const input = mocked.importRepositoryAgents.mock.calls[0]?.[0];
    expect(input).toMatchObject({
      projectId: "p-1",
      repositoryId: "repo-1",
      selections: [
        { file: "revisor.md", contentHash: "hash-revisor" },
        { file: "docs.md", contentHash: "hash-docs" },
      ],
    });
    expect(input?.requestId).not.toBe("");

    expect(
      await within(dialog).findByText(/Añadidos al Equipo: revisor\./),
    ).toBeInTheDocument();
    expect(dialog).toHaveTextContent(
      "docs.md no se importó: el archivo cambió desde la vista previa.",
    );
    // Se vuelve a buscar y no queda nada marcado.
    await waitFor(() => {
      expect(mocked.scanRepositoryAgents).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(
        within(dialog).getByRole("button", { name: "Importar 0 agentes" }),
      ).toBeDisabled();
    });
  });

  it("sin agentes ni configuración de Codex no abre nada al vincular", async () => {
    renderSection();
    await link();
    await waitFor(() => {
      expect(mocked.scanRepositoryAgents).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("si la búsqueda falla al vincular, el vínculo queda hecho y no se abre nada", async () => {
    mocked.scanRepositoryAgents.mockRejectedValue(new Error("disco"));
    renderSection();
    await link();
    await waitFor(() => {
      expect(mocked.scanRepositoryAgents).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("informa de la configuración de Codex sin ofrecer importarla", async () => {
    mocked.scanRepositoryAgents.mockResolvedValue(scan({ codexConfig: true }));
    renderSection();
    await link();
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent(
      "Este repositorio tiene configuración de Codex",
    );
    expect(dialog).toHaveTextContent("la app no lanza Codex en él");
    expect(within(dialog).queryAllByRole("checkbox")).toHaveLength(0);
    expect(
      within(dialog).getByRole("button", { name: "Importar 0 agentes" }),
    ).toBeDisabled();
  });

  it("«Buscar agentes…» busca a petición desde la fila del repositorio", async () => {
    mocked.scanRepositoryAgents.mockResolvedValue(
      scan({ candidates: [candidate()], truncated: true }),
    );
    renderSection();
    fireEvent.click(
      await screen.findByRole("button", { name: "Buscar agentes…" }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(
      await within(dialog).findByRole("checkbox", { name: "revisor" }),
    ).not.toBeChecked();
    expect(dialog).toHaveTextContent("solo se muestran los primeros");

    fireEvent.click(within(dialog).getByRole("button", { name: "Cerrar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});
