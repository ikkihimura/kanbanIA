// HU-039: clave de API de Anthropic en Sistema → Ejecuciones. Guardar, sustituir y borrar; la
// clave nunca se vuelve a mostrar ni aparece en errores, en la consola o en el documento.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ErrorPayload } from "../../contracts/generated/ErrorPayload";
import * as commands from "../../shared/ipc/commands";
import {
  ApiKeyPanel,
  EMPTY_KEY_MESSAGE,
  GENERIC_SAVE_ERROR,
  INVALID_KEY_MESSAGE,
  SECRET_STORE_MESSAGE,
  SECRET_STORE_TIMEOUT_MESSAGE,
} from "./ApiKeyPanel";

// Solo se simulan las llamadas IPC; errores y helpers son los reales.
vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getApiKeyStatus: vi.fn(),
  setAnthropicApiKey: vi.fn(),
  deleteAnthropicApiKey: vi.fn(),
  setUnsavedChanges: vi.fn(),
}));

const mocked = vi.mocked(commands);

// Valor de prueba con la forma de una clave (no es una clave real).
const KEY = `sk-ant-test-${"x".repeat(30)}`;

const KEYCHAIN: ErrorPayload = {
  code: "secret_store_unavailable",
  message:
    "No se pudo usar el llavero del sistema (no está disponible, está bloqueado o se denegó el acceso). Vuelve a intentarlo.",
  recoverable: true,
};

const CONSOLE_METHODS = ["log", "info", "warn", "error", "debug"] as const;
const consoleSpies: { calls: unknown[][]; restore: () => void }[] = [];

/** Todo lo guardado en un almacenamiento del navegador, como texto. */
function storageText(storage: Storage): string {
  const entries: string[] = [];
  for (let i = 0; i < storage.length; i++) {
    const name = storage.key(i);
    if (name !== null) entries.push(`${name}=${storage.getItem(name) ?? ""}`);
  }
  return entries.join("\n");
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getApiKeyStatus.mockResolvedValue({ configured: false });
  mocked.setUnsavedChanges.mockResolvedValue(undefined);
  for (const method of CONSOLE_METHODS) {
    const spy = vi.spyOn(console, method);
    consoleSpies.push({
      calls: spy.mock.calls,
      restore: () => {
        spy.mockRestore();
      },
    });
  }
});

afterEach(() => {
  // Ninguna llamada a la consola lleva la clave.
  for (const spy of consoleSpies) {
    for (const call of spy.calls)
      expect(JSON.stringify(call)).not.toContain("sk-ant-test");
    spy.restore();
  }
  consoleSpies.length = 0;
  // Ni el almacenamiento del navegador ni la URL.
  expect(storageText(localStorage)).not.toContain("sk-ant-test");
  expect(storageText(sessionStorage)).not.toContain("sk-ant-test");
  expect(window.location.href).not.toContain("sk-ant-test");
});

function keyField() {
  return screen.findByLabelText(/^(Nueva clave de API|Clave de API)$/);
}

/** Lo visible y lo que un lector de pantalla leería (atributos incluidos), sin la clave. */
function expectKeyNotShown() {
  const html = document.body.innerHTML;
  expect(html).not.toContain(KEY);
  expect(html).not.toContain("sk-ant-test");
}

describe("Clave de API de Anthropic", () => {
  it("sin clave dice que no hay ninguna y el campo es de contraseña sin autocompletar", async () => {
    render(<ApiKeyPanel />);
    expect(
      await screen.findByText("No hay ninguna clave guardada"),
    ).toBeInTheDocument();
    const field = await keyField();
    expect(field).toHaveAttribute("type", "password");
    expect(field).toHaveAttribute("autocomplete", "off");
    expect(field).toHaveAttribute("spellcheck", "false");
    expect(field).toHaveAttribute("autocapitalize", "off");
    expect(field).toHaveAccessibleDescription(
      "Empieza por sk-ant- (solo letras, números, guiones y guiones bajos). Se guarda en el llavero del sistema y no se vuelve a mostrar.",
    );
    expect(
      screen.getByRole("button", { name: "Guardar clave" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Borrar clave…" })).toBeNull();
    expect(
      screen.getByText(
        /Los intentos con clave de API se cobran en tu cuenta de Anthropic, no en tu suscripción\. Exigen un tope de gasto\./,
      ),
    ).toBeInTheDocument();
  });

  it("guardar envía la clave, vacía el campo y solo muestra que hay una guardada", async () => {
    const user = userEvent.setup();
    mocked.setAnthropicApiKey.mockResolvedValue({ configured: true });
    render(<ApiKeyPanel />);
    const field = await keyField();
    await screen.findByText("No hay ninguna clave guardada");

    await user.type(field, KEY);
    // Con algo escrito, cerrar la ventana avisa (nunca se envía la clave al host).
    await waitFor(() => {
      expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(true);
    });
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));

    await waitFor(() => {
      expect(mocked.setAnthropicApiKey).toHaveBeenCalledWith(KEY);
    });
    expect(await screen.findByText("✓ Clave guardada.")).toBeInTheDocument();
    expect(
      screen.getByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
    expect(await keyField()).toHaveValue("");
    expect(
      screen.getByRole("button", { name: "Sustituir clave" }),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(mocked.setUnsavedChanges).toHaveBeenLastCalledWith(false);
    });
    for (const call of mocked.setUnsavedChanges.mock.calls)
      expect(JSON.stringify(call)).not.toContain("sk-ant-test");
    // Solo una lectura de estado: el nuevo lo devolvió el núcleo.
    expect(mocked.getApiKeyStatus).toHaveBeenCalledTimes(1);
    expectKeyNotShown();
  });

  it("con una clave guardada, sustituirla pide la nueva y lo confirma", async () => {
    const user = userEvent.setup();
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    mocked.setAnthropicApiKey.mockResolvedValue({ configured: true });
    render(<ApiKeyPanel />);
    expect(
      await screen.findByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
    const field = await screen.findByLabelText("Nueva clave de API");
    await user.type(field, `${KEY}{Enter}`);
    expect(await screen.findByText("✓ Clave sustituida.")).toBeInTheDocument();
    expect(mocked.setAnthropicApiKey).toHaveBeenCalledTimes(1);
    expect(field).toHaveValue("");
    expectKeyNotShown();
  });

  it("un error de validación va junto al campo con texto de la UI, nunca el del error", async () => {
    const user = userEvent.setup();
    mocked.setAnthropicApiKey.mockRejectedValue({
      code: "validation",
      message: "Mensaje del núcleo que no se muestra.",
      recoverable: true,
      field: "key",
    } satisfies ErrorPayload);
    render(<ApiKeyPanel />);
    const field = await keyField();
    await user.type(field, "no-es-una-clave");
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));

    await waitFor(() => {
      expect(field).toHaveAttribute("aria-invalid", "true");
    });
    expect(field).toHaveAccessibleDescription(
      expect.stringContaining(INVALID_KEY_MESSAGE),
    );
    expect(screen.queryByText(/Mensaje del núcleo/)).toBeNull();
    expect(screen.queryByText(GENERIC_SAVE_ERROR)).toBeNull();
    expect(document.body.innerHTML).not.toContain("no-es-una-clave");

    // Escribir de nuevo quita el error.
    await user.type(field, "x");
    expect(field).not.toHaveAttribute("aria-invalid");
  });

  it("vacío no se envía y lo dice junto al campo", async () => {
    const user = userEvent.setup();
    render(<ApiKeyPanel />);
    const field = await keyField();
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));
    expect(field).toHaveAccessibleDescription(
      expect.stringContaining(EMPTY_KEY_MESSAGE),
    );
    expect(mocked.setAnthropicApiKey).not.toHaveBeenCalled();
  });

  it("un error de deserialización con la clave en el mensaje nunca la muestra (B8)", async () => {
    const user = userEvent.setup();
    // Como lo devolvería Tauri si fallara la deserialización: texto con la clave, sin `code`.
    mocked.setAnthropicApiKey.mockRejectedValue(
      `invalid args \`input\` for command \`set_anthropic_api_key\`: invalid type: string "${KEY}"`,
    );
    render(<ApiKeyPanel />);
    const field = await keyField();
    await user.type(field, KEY);
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      GENERIC_SAVE_ERROR,
    );
    expectKeyNotShown();
    // Lo mismo con un `validation` cuyo mensaje trajera la clave: se usa el texto de la UI.
    mocked.setAnthropicApiKey.mockRejectedValue({
      code: "validation",
      message: `invalid type: string "${KEY}"`,
      recoverable: true,
      field: "key",
    } satisfies ErrorPayload);
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));
    await waitFor(() => {
      expect(field).toHaveAttribute("aria-invalid", "true");
    });
    expect(screen.getByRole("alert")).toHaveTextContent(INVALID_KEY_MESSAGE);
    expectKeyNotShown();
  });

  it("tras un error al guardar vuelve a leer el estado (el llavero pudo cambiar)", async () => {
    const user = userEvent.setup();
    mocked.setAnthropicApiKey.mockRejectedValue({
      code: "internal",
      message: "No se sabe si la clave se guardó.",
      recoverable: true,
    } satisfies ErrorPayload);
    render(<ApiKeyPanel />);
    await screen.findByText("No hay ninguna clave guardada");
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    await user.type(await keyField(), KEY);
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));
    expect(
      await screen.findByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
    expect(mocked.getApiKeyStatus).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("alert")).toHaveTextContent(GENERIC_SAVE_ERROR);
    expectKeyNotShown();
  });

  it("si el llavero agota el tiempo, dice que no se sabe si se guardó y relee el estado", async () => {
    const user = userEvent.setup();
    mocked.setAnthropicApiKey.mockRejectedValue({
      code: "secret_store_timeout",
      message: `El llavero del sistema no respondió a tiempo ${KEY}`,
      recoverable: true,
    } satisfies ErrorPayload);
    render(<ApiKeyPanel />);
    await screen.findByText("No hay ninguna clave guardada");
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    await user.type(await keyField(), KEY);
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));
    expect(
      await screen.findByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent(
      SECRET_STORE_TIMEOUT_MESSAGE,
    );
    expect(mocked.getApiKeyStatus).toHaveBeenCalledTimes(2);
    expectKeyNotShown();
  });

  it("si el llavero falla al guardar, lo dice y la clave no se da por guardada", async () => {
    const user = userEvent.setup();
    mocked.setAnthropicApiKey.mockRejectedValue(KEYCHAIN);
    render(<ApiKeyPanel />);
    const field = await keyField();
    await user.type(field, KEY);
    await user.click(screen.getByRole("button", { name: "Guardar clave" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      SECRET_STORE_MESSAGE,
    );
    expect(SECRET_STORE_MESSAGE).toMatch(
      /^No se pudo acceder al llavero del sistema\./,
    );
    expect(
      await screen.findByText("No hay ninguna clave guardada"),
    ).toBeInTheDocument();
    expect(mocked.getApiKeyStatus).toHaveBeenCalledTimes(2);
    expect(screen.queryByText(/✓/)).toBeNull();
    expectKeyNotShown();
  });

  it("borrar pide confirmación accesible; cancelar devuelve el foco y borrar actualiza el estado", async () => {
    const user = userEvent.setup();
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    mocked.deleteAnthropicApiKey.mockResolvedValue({ configured: false });
    render(<ApiKeyPanel />);
    const trigger = await screen.findByRole("button", {
      name: "Borrar clave…",
    });

    await user.click(trigger);
    const dialog = screen.getByRole("alertdialog", {
      name: "¿Borrar la clave de API del llavero del sistema?",
    });
    expect(dialog).toHaveAccessibleDescription(
      /tendrás que pegarla de nuevo\. Los intentos que ya se lanzaron conservan la clave que recibieron\./,
    );
    expect(
      within(dialog).getByRole("button", { name: "Cancelar" }),
    ).toHaveFocus();
    // Mientras se confirma, no se puede sustituir.
    expect(
      screen.getByRole("button", { name: "Sustituir clave" }),
    ).toBeDisabled();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(mocked.deleteAnthropicApiKey).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Borrar clave…" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Borrar clave…" }));
    await user.click(
      within(screen.getByRole("alertdialog")).getByRole("button", {
        name: "Borrar",
      }),
    );
    expect(await screen.findByText("✓ Clave borrada.")).toBeInTheDocument();
    expect(mocked.deleteAnthropicApiKey).toHaveBeenCalledTimes(1);
    const status = screen.getByText("No hay ninguna clave guardada");
    expect(status.closest("p")).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Borrar clave…" })).toBeNull();
    expect(
      screen.getByRole("button", { name: "Guardar clave" }),
    ).toBeInTheDocument();
  });

  it("si el llavero falla al borrar, lo dice en la confirmación y la clave sigue guardada", async () => {
    const user = userEvent.setup();
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    mocked.deleteAnthropicApiKey.mockRejectedValue(KEYCHAIN);
    render(<ApiKeyPanel />);
    await user.click(
      await screen.findByRole("button", { name: "Borrar clave…" }),
    );
    const dialog = screen.getByRole("alertdialog");
    await user.click(within(dialog).getByRole("button", { name: "Borrar" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      SECRET_STORE_MESSAGE,
    );
    expect(
      screen.getByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
    // Vuelve a leer el estado tras el error.
    await waitFor(() => {
      expect(mocked.getApiKeyStatus).toHaveBeenCalledTimes(2);
    });
  });

  it("si no se puede comprobar el llavero, lo dice y permite volver a comprobar", async () => {
    const user = userEvent.setup();
    mocked.getApiKeyStatus.mockRejectedValueOnce(KEYCHAIN);
    render(<ApiKeyPanel />);
    expect(
      await screen.findByText(/No se pudo comprobar el llavero del sistema/),
    ).toBeInTheDocument();
    mocked.getApiKeyStatus.mockResolvedValue({ configured: true });
    await user.click(
      screen.getByRole("button", { name: "Volver a comprobar" }),
    );
    expect(
      await screen.findByText("Guardada en el llavero del sistema"),
    ).toBeInTheDocument();
  });
});
