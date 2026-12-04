import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getUserProfile } from "../../shared/ipc/commands";
import { WalkableBuilding, forgetBuildingPlace } from "./WalkableBuilding";

vi.mock("../../shared/ipc/commands", async (original) => ({
  ...(await original<typeof import("../../shared/ipc/commands")>()),
  getUserProfile: vi.fn(),
}));

// jsdom no maqueta: se le da un edificio de dos plantas con pasillos de 6 tramos de 32 px
// (puerta en el 0, escalera en el 5). Arriba «Alfa», con una habitación ante los tramos 2 y 3;
// abajo «Beta», tranquila.
const CORRIDORS: Record<string, [number, number, number, number]> = {
  alfa: [0, 90, 192, 150],
  beta: [0, 240, 192, 300],
};

function rectOf(el: Element): [number, number, number, number] {
  if (el.classList.contains("building__walk")) return [0, 0, 192, 300];
  if (el.classList.contains("room")) return [64, 20, 128, 80];
  if (el.classList.contains("floor__corridor"))
    return (
      CORRIDORS[el.closest<HTMLElement>("li")?.dataset.project ?? ""] ?? [
        0, 0, 0, 0,
      ]
    );
  return [0, 0, 0, 0];
}

const onEnter = vi.fn<(project: string) => void>();
const onOpen = vi.fn();

function renderBuilding() {
  return render(
    <WalkableBuilding>
      <ol className="building__floors">
        <li className="floor" data-project="alfa">
          <button
            type="button"
            className="floor__enter"
            onClick={() => {
              onEnter("alfa");
            }}
          >
            <span className="floor__name">Alfa</span>
          </button>
          <button type="button" className="room" onClick={onOpen}>
            <span className="room__story">#7 Login</span>
          </button>
          <div className="floor__corridor" data-testid="pasillo-alfa" />
        </li>
        <li className="floor" data-project="beta">
          <button
            type="button"
            className="floor__enter"
            onClick={() => {
              onEnter("beta");
            }}
          >
            <span className="floor__name">Beta</span>
          </button>
          <div className="floor__corridor" data-testid="pasillo-beta" />
        </li>
      </ol>
    </WalkableBuilding>,
  );
}

async function player(): Promise<Element> {
  await screen.findByText(/Tu personaje/);
  return vi.waitFor(() => {
    const el = document.querySelector(".building__player");
    if (el === null) throw new Error("sin personaje");
    return el;
  });
}

const press = (room: HTMLElement, ...keys: string[]) => {
  for (const key of keys) fireEvent.keyDown(room, { key });
};

describe("recorrido del edificio con el personaje de la persona", () => {
  beforeEach(() => {
    forgetBuildingPlace();
    onEnter.mockClear();
    onOpen.mockClear();
    vi.mocked(getUserProfile).mockResolvedValue({
      name: "Ikki",
      avatar: {
        head: 0,
        skin: 1,
        eyes: 0,
        mouth: 0,
        hair: 1,
        hairColor: 0,
        accessory: 0,
        background: 2,
      },
      revision: 1,
    });
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
      function (this: Element) {
        const [left, top, right, bottom] = rectOf(this);
        return new DOMRect(left, top, right - left, bottom - top);
      },
    );
    // Sin animación de paso: las pruebas miran dónde queda, no los cuadros.
    vi.stubGlobal(
      "matchMedia",
      vi.fn(() => ({ matches: true })),
    );
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("entra por la planta baja y camina por el pasillo sin salirse; la puerta entra en el proyecto", async () => {
    renderBuilding();
    const walk = screen.getByRole("group", { name: "Recorrido del edificio" });
    const me = await player();
    // Planta baja (Beta), tramo 3 de 6.
    expect(me.getAttribute("transform")).toBe("translate(94 244) scale(2)");
    walk.focus();
    press(walk, "Enter");
    expect(onEnter).not.toHaveBeenCalled();

    press(walk, "ArrowLeft", "ArrowLeft", "ArrowLeft", "ArrowLeft");
    expect(me.getAttribute("transform")).toBe("translate(-2 244) scale(2)");
    expect(me).toHaveAttribute("data-facing", "left");
    expect(screen.getByRole("status")).toHaveTextContent(
      "Estás en la puerta de Beta: pulsa Intro para entrar.",
    );
    press(walk, "Enter");
    expect(onEnter).toHaveBeenCalledExactlyOnceWith("beta");
    expect(document.querySelector("[style]")).toBeNull();
  });

  it("solo cambia de planta en la escalera; ante una habitación, Intro abre su mesa", async () => {
    renderBuilding();
    const walk = screen.getByRole("group", { name: "Recorrido del edificio" });
    const me = await player();
    walk.focus();
    // En mitad del pasillo, arriba no hace nada (solo se gira).
    press(walk, "ArrowUp");
    expect(me.getAttribute("transform")).toBe("translate(94 244) scale(2)");
    expect(me).toHaveAttribute("data-facing", "up");

    press(walk, "ArrowRight", "ArrowRight", "ArrowRight");
    expect(me.getAttribute("transform")).toBe("translate(158 244) scale(2)");
    expect(screen.getByRole("status")).toHaveTextContent(
      "Estás en la escalera: sube o baja con las flechas.",
    );
    // No hay planta más abajo.
    press(walk, "ArrowDown");
    expect(me.getAttribute("transform")).toBe("translate(158 244) scale(2)");
    press(walk, "ArrowUp");
    expect(me.getAttribute("transform")).toBe("translate(158 94) scale(2)");

    press(walk, "ArrowLeft", "ArrowLeft");
    expect(screen.getByRole("status")).toHaveTextContent(
      "Estás ante #7 Login: pulsa Intro para abrir su mesa.",
    );
    press(walk, " ");
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(onEnter).not.toHaveBeenCalled();
  });

  it("un clic en una planta lleva allí al personaje; en un control, no; y las flechas dentro de un control tampoco", async () => {
    renderBuilding();
    const walk = screen.getByRole("group", { name: "Recorrido del edificio" });
    const me = await player();
    fireEvent.click(screen.getByRole("button", { name: "#7 Login" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "Beta" }), {
      key: "ArrowLeft",
    });
    expect(me.getAttribute("transform")).toBe("translate(94 244) scale(2)");

    // Pasillo de Alfa, tramo 1: sube por la escalera y llega mirando a la izquierda.
    fireEvent.click(screen.getByTestId("pasillo-alfa"), { clientX: 40 });
    expect(me.getAttribute("transform")).toBe("translate(30 94) scale(2)");
    expect(me).toHaveAttribute("data-facing", "left");
    expect(walk).toHaveFocus();
  });

  it("recuerda el sitio durante la sesión, por proyecto", async () => {
    const first = renderBuilding();
    const walk = screen.getByRole("group", { name: "Recorrido del edificio" });
    await player();
    walk.focus();
    press(walk, "ArrowRight", "ArrowRight", "ArrowUp", "ArrowLeft");
    first.unmount();
    renderBuilding();
    // Planta de Alfa, tramo 4.
    expect((await player()).getAttribute("transform")).toBe(
      "translate(126 94) scale(2)",
    );
  });

  it("sin medidas no dibuja personaje ni ofrece el recorrido al teclado", () => {
    vi.restoreAllMocks();
    renderBuilding();
    expect(document.querySelector(".building__walker")).toBeNull();
    expect(
      screen.getByRole("group", { name: "Recorrido del edificio" }),
    ).not.toHaveAttribute("tabindex");
  });
});
