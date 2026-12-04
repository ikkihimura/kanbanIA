import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getUserProfile } from "../../shared/ipc/commands";
import { WalkableRoom } from "./WalkableRoom";

vi.mock("../../shared/ipc/commands", async (original) => ({
  ...(await original<typeof import("../../shared/ipc/commands")>()),
  getUserProfile: vi.fn(),
}));

// jsdom no maqueta: se le da una sala de 10 × 6 baldosas (borde 4, pared 52) con un personaje
// arriba (columnas 4–5, filas 0–1) y la mesa debajo (columnas 4–5, fila 3).
const RECTS: Record<string, [number, number, number, number]> = {
  mesa__room: [0, 0, 328, 252],
  mesa__seats: [0, 0, 328, 252],
  mesa__open: [132, 56, 196, 120],
  mesa__table: [132, 152, 196, 184],
};

function rectOf(el: Element): [number, number, number, number] {
  for (const [name, rect] of Object.entries(RECTS))
    if (el.classList.contains(name)) return rect;
  return [0, 0, 0, 0];
}

const onTalk = vi.fn();

function renderRoom() {
  return render(
    <WalkableRoom>
      <ul className="mesa__seats">
        <li className="mesa__seat">
          <button
            type="button"
            className="mesa__open"
            aria-label="Ver conversación de Ana (A-1)"
            onClick={onTalk}
          />
        </li>
        <li className="mesa__table" aria-hidden="true" />
      </ul>
    </WalkableRoom>,
  );
}

async function player(): Promise<Element> {
  await screen.findByText(/Tu personaje/);
  const found = await vi.waitFor(() => {
    const el = document.querySelector(".mesa__player");
    if (el === null) throw new Error("sin personaje");
    return el;
  });
  return found;
}

describe("sala por la que camina la persona", () => {
  beforeEach(() => {
    onTalk.mockClear();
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
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.classList.contains("mesa__seats") ? 320 : 0;
      },
    );
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.classList.contains("mesa__seats") ? 244 : 0;
      },
    );
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("entra por abajo, se mueve con las flechas y no atraviesa la mesa", async () => {
    renderRoom();
    const room = screen.getByRole("group", { name: "Sala de la mesa" });
    const me = await player();
    // Baldosa (5, 5): la libre más cercana a la puerta.
    expect(me.getAttribute("transform")).toBe("translate(162 196) scale(2)");

    room.focus();
    fireEvent.keyDown(room, { key: "ArrowUp" });
    expect(me.getAttribute("transform")).toBe("translate(162 164) scale(2)");
    // Encima está la mesa: no avanza.
    fireEvent.keyDown(room, { key: "ArrowUp" });
    expect(me.getAttribute("transform")).toBe("translate(162 164) scale(2)");
    expect(document.querySelector("[style]")).toBeNull();
  });

  it("junto a un agente lo dice y Intro abre su conversación", async () => {
    renderRoom();
    const room = screen.getByRole("group", { name: "Sala de la mesa" });
    await player();
    room.focus();
    fireEvent.keyDown(room, { key: "Enter" });
    expect(onTalk).not.toHaveBeenCalled();
    for (const key of [
      "ArrowUp",
      "ArrowLeft",
      "ArrowLeft",
      "ArrowUp",
      "ArrowUp",
    ])
      fireEvent.keyDown(room, { key });
    expect(screen.getByRole("status")).toHaveTextContent(
      "Estás junto a Ana (A-1): pulsa Intro para ver su conversación.",
    );
    fireEvent.keyDown(room, { key: "Enter" });
    expect(onTalk).toHaveBeenCalledTimes(1);
  });

  it("las flechas dentro de un control de la mesa no mueven al personaje", async () => {
    renderRoom();
    const me = await player();
    fireEvent.keyDown(screen.getByRole("button"), { key: "ArrowUp" });
    expect(me.getAttribute("transform")).toBe("translate(162 196) scale(2)");
  });

  it("un clic en una baldosa lleva allí al personaje; en un personaje, no", async () => {
    // Con movimiento reducido aparece en el destino, sin pasos intermedios.
    vi.stubGlobal(
      "matchMedia",
      vi.fn(() => ({ matches: true })),
    );
    renderRoom();
    const room = screen.getByRole("group", { name: "Sala de la mesa" });
    const me = await player();
    fireEvent.click(screen.getByRole("button"));
    expect(me.getAttribute("transform")).toBe("translate(162 196) scale(2)");
    // Baldosa (0, 2).
    fireEvent.click(room, { clientX: 4 + 10, clientY: 56 + 2 * 32 + 10 });
    expect(me.getAttribute("transform")).toBe("translate(2 100) scale(2)");
    expect(room).toHaveFocus();
    vi.unstubAllGlobals();
  });

  it("sin medidas no dibuja personaje ni ofrece la sala al teclado", () => {
    vi.restoreAllMocks();
    renderRoom();
    expect(document.querySelector(".mesa__walker")).toBeNull();
    expect(
      screen.getByRole("group", { name: "Sala de la mesa" }),
    ).not.toHaveAttribute("tabindex");
  });
});
