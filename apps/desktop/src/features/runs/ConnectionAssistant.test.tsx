import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AcpAgent } from "../../contracts/generated/AcpAgent";
import type { AgentConnection } from "../../contracts/generated/AgentConnection";
import type { ConnectionStep } from "../../contracts/generated/ConnectionStep";
import type { RunSettings } from "../../contracts/generated/RunSettings";
import type { SignInOutcome } from "../../contracts/generated/SignInOutcome";
import * as commands from "../../shared/ipc/commands";
import {
  ConnectionAssistantDialog,
  ConnectionOffer,
} from "./ConnectionAssistant";

vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getRunSettings: vi.fn(),
  updateRunSettings: vi.fn(),
  checkAgentConnection: vi.fn(),
  startAgentSignIn: vi.fn(),
  cancelAgentSignIn: vi.fn(),
  getCodexHomeStatus: vi.fn(),
  getApiKeyStatus: vi.fn(),
}));

const mocked = vi.mocked(commands);

function settings(overrides: Partial<RunSettings> = {}): RunSettings {
  return {
    maxConcurrency: 3,
    timeoutMinutes: 45,
    idleMinutes: 10,
    claudeAcpPath: null,
    codexAcpPath: null,
    nodePath: null,
    approvalNotifications: true,
    retentionDays: 30,
    defaultCostLimitUsdMicros: null,
    localModelBaseUrl: null,
    localModelName: null,
    revision: 7,
    ...overrides,
  };
}

function step(
  kind: ConnectionStep["kind"],
  state: ConnectionStep["state"],
  message: string,
): ConnectionStep {
  return { kind, state, message };
}

const OWN: Record<AcpAgent, ConnectionStep["kind"]> = {
  claudeCode: "session",
  codex: "session",
  claudeCodeApiKey: "apiKey",
  codexLocal: "localModel",
};

/** Una vía con el adaptador listo y su paso propio en el estado dado. */
function connection(
  agent: AcpAgent,
  own: ConnectionStep["state"],
  adapter: ConnectionStep["state"] = "ok",
): AgentConnection {
  const steps = [
    step("adapter", adapter, `adaptador ${adapter}`),
    step("node", "ok", "node encontrado"),
    step(OWN[agent], own, `propio ${own}`),
  ];
  return {
    agent,
    steps,
    ready: steps.every((s) => s.state === "ok" || s.state === "unknown"),
    canSignIn: agent === "claudeCode" || agent === "codex",
  };
}

const route = (name: string) =>
  screen.getByRole("listitem", { name: new RegExp(`^${name}`) });

describe("asistente de conexión de agentes (HU-046)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocked.getRunSettings.mockResolvedValue(settings());
    mocked.getApiKeyStatus.mockResolvedValue({ configured: false });
    mocked.getCodexHomeStatus.mockResolvedValue({
      path: "/datos/codex-home",
      signedIn: false,
    });
    mocked.cancelAgentSignIn.mockResolvedValue(true);
    mocked.checkAgentConnection.mockImplementation((agent) =>
      Promise.resolve(
        connection(agent, agent === "claudeCode" ? "ok" : "missing"),
      ),
    );
  });

  it("muestra por cada vía los pasos que comprueba el núcleo, con el estado en texto", async () => {
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    expect(
      screen.getByRole("dialog", { name: "Conectar un agente" }),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(mocked.checkAgentConnection).toHaveBeenCalledTimes(4);
    });
    const claude = route("Claude Code con suscripción");
    await within(claude).findByText("Lista");
    expect(claude).toHaveTextContent("✓ Listo Sesión: propio ok");
    const codex = route("Codex con suscripción");
    expect(within(codex).getByText("Falta algo")).toBeInTheDocument();
    expect(codex).toHaveTextContent("✗ Falta Sesión: propio missing");
    expect(route("Claude Code con clave de API")).toHaveTextContent(
      "✗ Falta Clave de API: propio missing",
    );
    expect(route("Codex con modelo local")).toHaveTextContent(
      "✗ Falta Modelo local: propio missing",
    );
    // Solo las vías con suscripción ofrecen iniciar sesión.
    expect(
      within(claude).getByRole("button", { name: "Volver a iniciar sesión…" }),
    ).toBeEnabled();
    expect(
      within(codex).getByRole("button", { name: "Iniciar sesión" }),
    ).toBeEnabled();
    expect(
      within(route("Codex con modelo local")).queryByRole("button", {
        name: /niciar sesión/,
      }),
    ).toBeNull();
    expect(document.querySelector("[style]")).toBeNull();
  });

  it("guardar las rutas conserva el resto de la configuración y vuelve a comprobar las vías", async () => {
    mocked.updateRunSettings.mockResolvedValue(
      settings({ claudeAcpPath: "/opt/claude-agent-acp", revision: 8 }),
    );
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    const input = await screen.findByLabelText(
      "Adaptador de Claude Code (ACP)",
    );
    const save = screen.getByRole("button", { name: "Guardar rutas" });
    expect(save).toBeDisabled();
    fireEvent.change(input, { target: { value: " /opt/claude-agent-acp " } });
    fireEvent.click(save);
    await screen.findByText(/Rutas guardadas/);
    expect(mocked.updateRunSettings).toHaveBeenCalledExactlyOnceWith({
      expectedRevision: 7,
      maxConcurrency: 3,
      timeoutMinutes: 45,
      approvalNotifications: true,
      claudeAcpPath: "/opt/claude-agent-acp",
      codexAcpPath: null,
      nodePath: null,
    });
    await waitFor(() => {
      expect(mocked.checkAgentConnection).toHaveBeenCalledTimes(8);
    });
  });

  it("un error de ruta se muestra en su campo", async () => {
    mocked.updateRunSettings.mockRejectedValue({
      code: "validation",
      message: "La ruta no existe.",
      recoverable: true,
      field: "codexAcpPath",
    });
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    const input = await screen.findByLabelText("Adaptador de Codex (ACP)");
    fireEvent.change(input, { target: { value: "/no/existe" } });
    fireEvent.click(screen.getByRole("button", { name: "Guardar rutas" }));
    await waitFor(() => {
      expect(input).toHaveAccessibleDescription(/La ruta no existe\./);
    });
    expect(input).toBeInvalid();
  });

  it("inicia sesión desde la app, deja cancelar y vuelve a comprobar al terminar", async () => {
    let finish: (outcome: SignInOutcome) => void = () => undefined;
    mocked.startAgentSignIn.mockReturnValue(
      new Promise<SignInOutcome>((resolve) => {
        finish = resolve;
      }),
    );
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(mocked.checkAgentConnection).toHaveBeenCalledTimes(4);
    });
    const codex = route("Codex con suscripción");
    fireEvent.click(
      await within(codex).findByRole("button", { name: "Iniciar sesión" }),
    );
    expect(mocked.startAgentSignIn).toHaveBeenCalledExactlyOnceWith("codex");
    await within(codex).findByText(/debería abrirse el navegador/);
    fireEvent.click(
      within(codex).getByRole("button", { name: "Cancelar inicio de sesión" }),
    );
    expect(mocked.cancelAgentSignIn).toHaveBeenCalledTimes(1);

    finish("completed");
    await within(codex).findByText(/Inicio de sesión completado/);
    await waitFor(() => {
      expect(mocked.checkAgentConnection).toHaveBeenCalledTimes(5);
    });
    expect(mocked.checkAgentConnection).toHaveBeenLastCalledWith("codex");
  });

  it("si no se pudo, explica cómo hacerlo en una terminal con la orden exacta", async () => {
    mocked.startAgentSignIn.mockImplementation((agent) =>
      Promise.resolve(agent === "codex" ? "failed" : "timedOut"),
    );
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    const codex = route("Codex con suscripción");
    fireEvent.click(
      await within(codex).findByRole("button", { name: "Iniciar sesión" }),
    );
    await within(codex).findByText(/No se pudo iniciar sesión desde la app/);
    expect(
      await within(codex).findByText(/CODEX_HOME=.*codex-home.* codex login/),
    ).toBeInTheDocument();

    const claude = route("Claude Code con suscripción");
    // Ya hay sesión: sustituirla exige confirmación; «Conservar» no lanza nada.
    fireEvent.click(
      within(claude).getByRole("button", { name: "Volver a iniciar sesión…" }),
    );
    expect(claude).toHaveTextContent("también en tu terminal");
    fireEvent.click(
      within(claude).getByRole("button", { name: "Conservar la sesión" }),
    );
    expect(mocked.startAgentSignIn).toHaveBeenCalledTimes(1);
    fireEvent.click(
      within(claude).getByRole("button", { name: "Volver a iniciar sesión…" }),
    );
    fireEvent.click(
      within(claude).getByRole("button", { name: "Sustituir la sesión" }),
    );
    await within(claude).findByText(/no terminó a tiempo/);
    expect(claude).toHaveTextContent("/login");
    // Sin recomprobación: no se completó nada.
    expect(mocked.checkAgentConnection).toHaveBeenCalledTimes(4);
  });

  it("sin adaptador que arranque no deja iniciar sesión; un error del núcleo se muestra", async () => {
    mocked.checkAgentConnection.mockImplementation((agent) =>
      Promise.resolve(
        connection(agent, "unknown", agent === "codex" ? "missing" : "ok"),
      ),
    );
    mocked.startAgentSignIn.mockRejectedValue({
      code: "validation",
      message: "Ya hay un inicio de sesión en curso.",
      recoverable: true,
      field: "agent",
    });
    render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    const codex = route("Codex con suscripción");
    expect(
      await within(codex).findByRole("button", { name: "Iniciar sesión" }),
    ).toBeDisabled();
    expect(codex).toHaveTextContent(
      "hace falta primero un adaptador que arranque",
    );
    // Con la sesión sin comprobar, la vía no se da por lista.
    expect(
      within(route("Claude Code con suscripción")).getByText(
        "Sin comprobar del todo",
      ),
    ).toBeInTheDocument();
    const claude = route("Claude Code con suscripción");
    fireEvent.click(
      within(claude).getByRole("button", { name: "Iniciar sesión" }),
    );
    expect(await within(claude).findByRole("alert")).toHaveTextContent(
      "Ya hay un inicio de sesión en curso.",
    );
  });

  it("cerrar con un inicio de sesión en curso lo cancela", async () => {
    mocked.startAgentSignIn.mockReturnValue(new Promise(() => undefined));
    const { unmount } = render(<ConnectionAssistantDialog onClose={vi.fn()} />);
    const claude = route("Claude Code con suscripción");
    fireEvent.click(
      await within(claude).findByRole("button", {
        name: "Volver a iniciar sesión…",
      }),
    );
    fireEvent.click(
      within(claude).getByRole("button", { name: "Sustituir la sesión" }),
    );
    await within(claude).findByText(/debería abrirse el navegador/);
    unmount();
    expect(mocked.cancelAgentSignIn).toHaveBeenCalledTimes(1);
  });

  it("la oferta de la mesa solo aparece sin ningún adaptador; abre el asistente y Escape lo cierra", async () => {
    const onClose = vi.fn();
    const first = render(
      <ConnectionOffer onlyWhenDisconnected onClose={onClose} />,
    );
    const open = await screen.findByRole("button", {
      name: "Conectar un agente…",
    });
    expect(screen.getByText(/No hay ningún agente conectado/)).toBeVisible();
    fireEvent.click(open);
    await screen.findByRole("dialog", { name: "Conectar un agente" });
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(open).toHaveFocus();
    first.unmount();

    mocked.getRunSettings.mockClear();
    mocked.getRunSettings.mockResolvedValue(
      settings({ codexAcpPath: "/opt/codex-acp" }),
    );
    const { container } = render(<ConnectionOffer onlyWhenDisconnected />);
    await waitFor(() => {
      expect(mocked.getRunSettings).toHaveBeenCalledTimes(1);
    });
    expect(container).toBeEmptyDOMElement();
  });
});
