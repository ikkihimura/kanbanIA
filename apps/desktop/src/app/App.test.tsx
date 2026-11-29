import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as commands from "../shared/ipc/commands";
import { App } from "./App";

// Los paneles se sustituyen por marcadores: aquí se prueba la composición (engranaje, diálogo,
// pestañas, foco), no cada panel, que tiene sus propias pruebas.
vi.mock("../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getStorageStatus: vi.fn(),
  onConfirmClose: vi.fn(),
}));
vi.mock("../features/projects/Workspace", () => ({
  Workspace: () => <button type="button">Botón del tablero</button>,
}));
vi.mock("../features/storage-status/StoragePanel", () => ({
  StoragePanel: () => <p>Panel de almacenamiento</p>,
}));
vi.mock("../features/backup/BackupPanel", () => ({
  BackupPanel: ({
    canCreate,
    onRestoring,
    onFinished,
  }: {
    canCreate: boolean;
    onRestoring: (restoring: boolean) => void;
    onFinished: (message: string | null) => void;
  }) => (
    <div>
      <p>Panel de copias{canCreate ? "" : " (solo restaurar)"}</p>
      <div role="alertdialog" aria-label="Confirmar restauración">
        <button
          type="button"
          onClick={() => {
            onRestoring(true);
          }}
        >
          Restaurar
        </button>
        <button
          type="button"
          onClick={() => {
            onFinished("Datos restaurados");
          }}
        >
          Terminar restauración
        </button>
      </div>
    </div>
  ),
}));
vi.mock("../features/runs/RunSettingsPanel", () => ({
  RunSettingsPanel: () => <input aria-label="Concurrencia" />,
}));
vi.mock("../features/runs/RetentionPanel", () => ({
  RetentionPanel: () => <p>Panel de limpieza</p>,
}));
vi.mock("../features/app-info/AppInfoPanel", () => ({
  AppInfoPanel: () => <p>Panel de versión</p>,
}));

const mocked = vi.mocked(commands);

beforeEach(() => {
  vi.clearAllMocks();
  mocked.onConfirmClose.mockResolvedValue(() => undefined);
  mocked.getStorageStatus.mockResolvedValue({
    status: "ready",
  } as Awaited<ReturnType<typeof commands.getStorageStatus>>);
});

async function renderReady() {
  render(<App />);
  return screen.findByRole("button", { name: "Sistema" });
}

describe("App: sistema", () => {
  it("el engranaje abre el diálogo modal con la pestaña activa enfocada y la app inerte", async () => {
    const user = userEvent.setup();
    const gear = await renderReady();
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(dialog).not.toBeVisible();
    expect(gear).toHaveAttribute("aria-expanded", "false");

    await user.click(gear);
    expect(screen.getByRole("dialog", { name: "Sistema" })).toBeVisible();
    expect(gear).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("tab", { name: "Almacenamiento" })).toHaveFocus();
    expect(screen.getByText("Panel de almacenamiento")).toBeVisible();
    // Fondo inerte: ni el tablero ni el engranaje se pueden usar.
    expect(
      screen.getByText("Botón del tablero").closest("[inert]"),
    ).not.toBeNull();
    expect(gear.closest("[inert]")).not.toBeNull();
  });

  it("tiene una pestaña por panel y cada una muestra el suyo", async () => {
    const user = userEvent.setup();
    await user.click(await renderReady());
    const tablist = screen.getByRole("tablist", {
      name: "Secciones del sistema",
    });
    expect(
      within(tablist)
        .getAllByRole("tab")
        .map((t) => t.textContent),
    ).toEqual([
      "Almacenamiento",
      "Copias de seguridad",
      "Ejecuciones",
      "Limpieza de ejecuciones",
      "Versión",
    ]);

    await user.click(
      screen.getByRole("tab", { name: "Limpieza de ejecuciones" }),
    );
    expect(screen.getByText("Panel de limpieza")).toBeVisible();
    expect(screen.getByText("Panel de almacenamiento")).not.toBeVisible();
    await user.click(screen.getByRole("tab", { name: "Copias de seguridad" }));
    expect(screen.getByText("Panel de copias")).toBeVisible();
  });

  it("Escape cierra, devuelve el foco al engranaje y conserva pestaña y borradores", async () => {
    const user = userEvent.setup();
    const gear = await renderReady();
    await user.click(gear);
    await user.click(screen.getByRole("tab", { name: "Ejecuciones" }));
    await user.type(screen.getByLabelText("Concurrencia"), "4");

    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { hidden: true })).not.toBeVisible();
    await act(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => {
            resolve(null);
          }),
        ),
    );
    expect(gear).toHaveFocus();
    expect(gear.closest("[inert]")).toBeNull();

    await user.click(gear);
    expect(screen.getByRole("tab", { name: "Ejecuciones" })).toHaveFocus();
    expect(screen.getByLabelText("Concurrencia")).toHaveValue("4");

    await user.click(screen.getByRole("button", { name: "Cerrar" }));
    expect(screen.getByRole("dialog", { hidden: true })).not.toBeVisible();
  });

  it("Escape dentro de una confirmación interior no cierra el diálogo", async () => {
    const user = userEvent.setup();
    await user.click(await renderReady());
    await user.click(screen.getByRole("tab", { name: "Copias de seguridad" }));
    screen.getByRole("button", { name: "Restaurar" }).focus();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Sistema" })).toBeVisible();
  });

  it("sin almacenamiento disponible no hay engranaje: estado y copias en la página", async () => {
    mocked.getStorageStatus.mockResolvedValue({
      status: "unavailable",
      error: { code: "storage_locked", message: "x", recoverable: true },
    });
    render(<App />);
    expect(
      await screen.findByText("Panel de copias (solo restaurar)"),
    ).toBeVisible();
    expect(screen.getByText("Panel de almacenamiento")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Sistema" }),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
  });

  it("Mayús+Tab desde «Cerrar» va a la pestaña activa, nunca a una no seleccionada", async () => {
    const user = userEvent.setup();
    await user.click(await renderReady());
    screen.getByRole("button", { name: "Cerrar" }).focus();
    await user.tab({ shift: true });
    expect(screen.getByRole("tab", { name: "Almacenamiento" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Cerrar" })).toHaveFocus();
  });

  it("durante una restauración solo «Copias» responde; el aviso final se ve en el diálogo", async () => {
    const user = userEvent.setup();
    await user.click(await renderReady());
    await user.click(screen.getByRole("tab", { name: "Copias de seguridad" }));
    await user.click(screen.getByRole("button", { name: "Restaurar" }));

    expect(screen.getByRole("button", { name: "Cerrar" })).toBeDisabled();
    expect(
      screen.getByLabelText("Concurrencia").closest("[inert]"),
    ).not.toBeNull();
    expect(
      screen.getByRole("button", { name: "Restaurar" }).closest("[inert]"),
    ).toBeNull();
    // Escape tampoco cierra a mitad de la restauración.
    if (document.activeElement instanceof HTMLElement)
      document.activeElement.blur();
    expect(document.activeElement).toBe(document.body);
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Sistema" })).toBeVisible();

    await user.click(
      screen.getByRole("button", { name: "Terminar restauración" }),
    );
    const dialog = screen.getByRole("dialog", { name: "Sistema" });
    expect(within(dialog).getByRole("status")).toHaveTextContent(
      "✓ Datos restaurados",
    );
    expect(screen.getByRole("button", { name: "Cerrar" })).toBeEnabled();
    // Tras restaurar el foco puede quedar en <body>: Escape sigue cerrando.
    if (document.activeElement instanceof HTMLElement)
      document.activeElement.blur();
    expect(document.activeElement).toBe(document.body);
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { hidden: true })).not.toBeVisible();
  });

  it("si el almacenamiento deja de estar listo con el diálogo abierto, la app no queda inerte", async () => {
    const user = userEvent.setup();
    await user.click(await renderReady());
    mocked.getStorageStatus.mockResolvedValue({
      status: "unavailable",
      error: { code: "storage_locked", message: "x", recoverable: true },
    });
    await user.click(screen.getByRole("tab", { name: "Copias de seguridad" }));
    await user.click(
      screen.getByRole("button", { name: "Terminar restauración" }),
    );

    expect(
      await screen.findByText("Panel de copias (solo restaurar)"),
    ).toBeVisible();
    expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
    expect(
      screen.getByText("Panel de copias (solo restaurar)").closest("[inert]"),
    ).toBeNull();
  });
});
