// HU-032: la pantalla de una historia tiene las pestañas «Mesa» (por defecto) e «Historia»
// (el editor). El editor sigue montado al cambiar de pestaña: su borrador no se pierde.
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StoryDetail } from "../../contracts/generated/StoryDetail";
import * as commands from "../../shared/ipc/commands";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import { StoryView } from "./StoryView";

vi.mock("../../shared/ipc/commands", async (importOriginal) => ({
  ...(await importOriginal<typeof commands>()),
  getStory: vi.fn(),
  setUnsavedChanges: vi.fn(),
}));

const tableProps = vi.fn();
const startProps = vi.fn();
vi.mock("../runs/StoryTable", () => ({
  StoryTable: (props: {
    visible: boolean;
    refreshSignal: number;
    onConversationOpenChange?: (open: boolean) => void;
    startRequested?: boolean;
    closed?: string | null;
  }) => {
    tableProps(props.visible, props.refreshSignal);
    startProps(props.startRequested, props.closed);
    return (
      <div>
        <p>Escena de la mesa</p>
        <button
          type="button"
          onClick={() => props.onConversationOpenChange?.(true)}
        >
          Abrir conversación
        </button>
        <button
          type="button"
          onClick={() => props.onConversationOpenChange?.(false)}
        >
          Cerrar conversación
        </button>
      </div>
    );
  },
}));

// El editor real tiene sus pruebas; aquí basta un borrador que cuenta como cambio sin guardar.
vi.mock("./StoryEditor", () => ({
  StoryEditor: ({ onBack }: { onBack: (notice?: string) => void }) => {
    const [value, setValue] = useState("");
    useUnsavedChangesGuard(value !== "");
    return (
      <div>
        <input
          aria-label="Borrador del editor"
          value={value}
          onChange={(event) => {
            setValue(event.target.value);
          }}
        />
        <button
          type="button"
          onClick={() => {
            onBack("Historia #7 guardada.");
          }}
        >
          Guardar y volver
        </button>
      </div>
    );
  },
}));

const mocked = vi.mocked(commands);
const onBack = vi.fn();

beforeEach(() => {
  vi.clearAllMocks();
  mocked.setUnsavedChanges.mockResolvedValue(undefined);
  mocked.getStory.mockResolvedValue({
    id: "s1",
    number: 7,
    title: "Listar recetas",
  } as unknown as StoryDetail);
});

function open() {
  const user = userEvent.setup();
  render(
    <StoryView
      projectId="p1"
      storyId="s1"
      onBack={onBack}
      onOpenStory={vi.fn()}
    />,
  );
  return user;
}

describe("Pantalla de la historia", () => {
  it("abre en «Mesa» con el título de la historia; «Historia» lleva al editor", async () => {
    const user = open();
    expect(screen.getByRole("tab", { name: "Mesa" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByText("Escena de la mesa")).toBeVisible();
    expect(
      await screen.findByRole("heading", { name: "#7 Listar recetas" }),
    ).toBeVisible();
    expect(screen.getByLabelText("Borrador del editor")).not.toBeVisible();
    expect(tableProps).toHaveBeenLastCalledWith(true, 0);

    await user.click(screen.getByRole("tab", { name: "Historia" }));
    expect(screen.getByRole("tab", { name: "Historia" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByLabelText("Borrador del editor")).toBeVisible();
    expect(screen.getByText("Escena de la mesa")).not.toBeVisible();
    // Oculta, la mesa deja de releer por intervalo.
    expect(tableProps).toHaveBeenLastCalledWith(false, 0);
  });

  it("el borrador sobrevive a ir a «Mesa» y volver, sin pedir confirmación", async () => {
    const user = open();
    await user.click(screen.getByRole("tab", { name: "Historia" }));
    await user.type(screen.getByLabelText("Borrador del editor"), "a medias");
    await user.click(screen.getByRole("tab", { name: "Mesa" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    // Volver a la mesa la relee (en «Historia» se preparan e inician intentos).
    expect(tableProps).toHaveBeenLastCalledWith(true, 1);
    await user.click(screen.getByRole("tab", { name: "Historia" }));
    expect(screen.getByLabelText("Borrador del editor")).toHaveValue(
      "a medias",
    );
  });

  it("al abrir, el foco va al título de la historia", async () => {
    open();
    const title = await screen.findByRole("heading", {
      name: "#7 Listar recetas",
    });
    expect(title).toHaveFocus();
  });

  it("el foco inicial no espera a que cargue la historia", () => {
    mocked.getStory.mockReturnValue(new Promise(() => undefined));
    open();
    expect(screen.getByRole("heading", { name: "Historia" })).toHaveFocus();
  });

  it("volver al proyecto desde la mesa: directo sin borrador", async () => {
    const user = open();
    await user.click(screen.getByRole("button", { name: "← Proyecto" }));
    expect(onBack).toHaveBeenCalledWith();
  });

  it("volver al proyecto desde la mesa con borrador pregunta antes", async () => {
    const user = open();
    await user.click(screen.getByRole("tab", { name: "Historia" }));
    await user.type(screen.getByLabelText("Borrador del editor"), "x");
    await user.click(screen.getByRole("tab", { name: "Mesa" }));

    await user.click(screen.getByRole("button", { name: "← Proyecto" }));
    expect(screen.getByRole("alertdialog")).toBeVisible();
    expect(onBack).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Seguir editando" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("button", { name: "← Proyecto" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "← Proyecto" }));
    await user.click(screen.getByRole("button", { name: "Salir sin guardar" }));
    expect(onBack).toHaveBeenCalledWith();
  });

  it("con una conversación abierta, pestañas y contenido quedan inertes (HU-033)", async () => {
    const user = open();
    const tablist = screen.getByRole("tablist", {
      name: "Vistas de la historia",
    });
    const content = tablist.parentElement;
    if (content === null) throw new Error("falta el contenedor");
    expect(content).not.toHaveAttribute("inert");
    await user.click(
      screen.getByRole("button", { name: "Abrir conversación" }),
    );
    expect(content).toHaveAttribute("inert");
    expect(content).toContainElement(
      screen.getByRole("button", { name: "← Proyecto" }),
    );
    // El mock no respeta `inert`: el aviso de cierre llega igual.
    await user.click(
      screen.getByRole("button", { name: "Cerrar conversación" }),
    );
    expect(content).not.toHaveAttribute("inert");
  });

  it("el editor sigue volviendo al proyecto con su aviso", async () => {
    const user = open();
    await user.click(screen.getByRole("tab", { name: "Historia" }));
    await user.click(screen.getByRole("button", { name: "Guardar y volver" }));
    expect(onBack).toHaveBeenCalledWith("Historia #7 guardada.");
  });

  it("abierta con la intención de empezar (HU-049): «Mesa» con el formulario pedido", () => {
    render(
      <StoryView
        projectId="p1"
        storyId="s1"
        onBack={onBack}
        onOpenStory={vi.fn()}
        startRequested
      />,
    );
    expect(screen.getByRole("tab", { name: "Mesa" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(startProps).toHaveBeenLastCalledWith(true, null);
  });

  it("sin la intención no se pide el formulario; aceptada o archivada se dice a la mesa", async () => {
    mocked.getStory.mockResolvedValue({
      id: "s1",
      number: 7,
      title: "Listar recetas",
      acceptedAt: "2026-12-01T10:00:00Z",
      archivedAt: null,
    } as unknown as StoryDetail);
    open();
    expect(startProps).toHaveBeenLastCalledWith(false, null);
    await screen.findByRole("heading", { name: "#7 Listar recetas" });
    expect(startProps).toHaveBeenLastCalledWith(false, "accepted");
  });
});
