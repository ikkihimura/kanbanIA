import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { Tabs } from "./Tabs";

type Key = "a" | "b" | "c";

function Harness({ keepMounted = false }: { keepMounted?: boolean }) {
  const [selected, setSelected] = useState<Key>("a");
  return (
    <Tabs
      label="Secciones"
      idPrefix="t"
      selected={selected}
      onSelect={setSelected}
      keepMounted={keepMounted}
      tabs={[
        { key: "a", label: "Uno", content: <input aria-label="Borrador" /> },
        { key: "b", label: "Dos", content: <p>Panel dos</p> },
        { key: "c", label: "Tres", content: <p>Panel tres</p> },
      ]}
    />
  );
}

describe("Tabs", () => {
  it("expone el patrón ARIA: una sola parada de tabulación y panel ligado a su pestaña", () => {
    render(<Harness />);
    expect(screen.getByRole("tablist", { name: "Secciones" })).toBeVisible();
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((t) => t.tabIndex)).toEqual([0, -1, -1]);
    expect(tabs[0]).toHaveAttribute("aria-selected", "true");
    const panel = screen.getByRole("tabpanel", { name: "Uno" });
    expect(tabs[0]).toHaveAttribute("aria-controls", panel.id);
  });

  it("se recorre con flechas (circulares), Inicio y Fin, moviendo el foco", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("tab", { name: "Uno" }));

    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Tres" })).toHaveFocus();
    expect(screen.getByRole("tabpanel", { name: "Tres" })).toBeVisible();

    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Uno" })).toHaveFocus();

    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: "Tres" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await user.keyboard("{Home}");
    expect(screen.getByRole("tab", { name: "Uno" })).toHaveFocus();
    expect(screen.getByRole("tabpanel", { name: "Uno" })).toBeVisible();
  });

  it("sin keepMounted solo existe el panel visible", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    await user.click(screen.getByRole("tab", { name: "Dos" }));
    expect(screen.getAllByRole("tabpanel")).toHaveLength(1);
    expect(screen.queryByLabelText("Borrador")).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Uno" })).not.toHaveAttribute(
      "aria-controls",
    );
  });

  it("con keepMounted, un borrador sobrevive al cambio de pestaña", async () => {
    const user = userEvent.setup();
    render(<Harness keepMounted />);
    await user.type(screen.getByLabelText("Borrador"), "a medias");

    await user.click(screen.getByRole("tab", { name: "Dos" }));
    expect(screen.getByLabelText("Borrador")).not.toBeVisible();
    expect(screen.getByText("Panel dos")).toBeVisible();

    await user.click(screen.getByRole("tab", { name: "Uno" }));
    expect(screen.getByLabelText("Borrador")).toHaveValue("a medias");
  });
});
