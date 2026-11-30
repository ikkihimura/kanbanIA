import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MarkdownPreview } from "./MarkdownPreview";

function renderMarkdown(source: string) {
  const { container } = render(<MarkdownPreview source={source} />);
  return container;
}

describe("MarkdownPreview", () => {
  it("renderiza Markdown habitual", () => {
    const container = renderMarkdown(
      "## Contexto\n\nTexto **importante**.\n\n- uno\n- dos\n\n| a | b |\n|---|---|\n| 1 | 2 |",
    );
    expect(
      screen.getByRole("heading", { level: 2, name: "Contexto" }),
    ).toBeInTheDocument();
    expect(container.querySelector("strong")).toHaveTextContent("importante");
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByRole("table")).toBeInTheDocument();
  });

  it("no crea elementos ni atributos a partir de HTML crudo", () => {
    const container = renderMarkdown(
      [
        "<script>window.__pwned = true</script>",
        '<img src="x" onerror="window.__pwned = true">',
        '<iframe src="https://example.com"></iframe>',
        '<div onclick="alert(1)">clic</div>',
        "<style>body{display:none}</style>",
      ].join("\n\n"),
    );
    for (const tag of ["script", "img", "iframe", "style", ".markdown div"]) {
      expect(container.querySelector(tag)).toBeNull();
    }
    expect(container.querySelector("[onerror], [onclick]")).toBeNull();
    expect(
      (window as unknown as { __pwned?: boolean }).__pwned,
    ).toBeUndefined();
  });

  it("no genera enlaces navegables, tampoco javascript:", () => {
    const container = renderMarkdown(
      "[seguro](https://example.com) y [malo](javascript:alert(1)) y <https://auto.link>",
    );
    expect(container.querySelector("a")).toBeNull();
    expect(screen.getByText("seguro")).toBeInTheDocument();
    expect(container.innerHTML).not.toContain("javascript:");
  });

  it("no carga imágenes remotas", () => {
    const container = renderMarkdown(
      "![diagrama](https://tracker.example/pixel.png)",
    );
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText("[imagen: diagrama]")).toBeInTheDocument();
  });

  it("muestra un estado vacío", () => {
    renderMarkdown("   ");
    expect(screen.getByText("Sin descripción.")).toBeInTheDocument();
  });
});

describe("MarkdownPreview, variante de chat (texto de agentes)", () => {
  it("sin encabezados reales, casillas ni ids; el resto del Markdown sigue", () => {
    const { container } = render(
      <>
        <MarkdownPreview
          variant="chat"
          source={
            "# Título\n\n###### Menor\n\nTexto **fuerte** y `código`.\n\n- [x] hecho\n- [ ] pendiente\n\nNota[^a] y [ancla](#x) y [fuera](https://example.com).\n\n[^a]: Al pie."
          }
        />
        <MarkdownPreview variant="chat" source={"Otra[^a].\n\n[^a]: Pie."} />
      </>,
    );
    expect(screen.queryByRole("heading")).toBeNull();
    expect(container.querySelector("h1, h2, h3, h4, h5, h6")).toBeNull();
    expect(screen.getByText("Título").tagName).toBe("STRONG");
    expect(screen.getByText("Menor").tagName).toBe("STRONG");
    expect(container.querySelector("input")).toBeNull();
    expect(
      Array.from(container.querySelectorAll(".task-list-item")).map((item) =>
        item.textContent.trim(),
      ),
    ).toEqual(["[x] hecho", "[ ] pendiente"]);
    expect(container.querySelector("[id], a, [href], section")).toBeNull();
    expect(screen.queryByText("Footnotes")).toBeNull();
    expect(screen.getAllByText("Notas al pie")).toHaveLength(2);
    expect(screen.getByText("fuerte").tagName).toBe("STRONG");
    expect(screen.getByText("código").tagName).toBe("CODE");
    // Un enlace interno se queda en su texto; uno externo enseña su destino sin navegar.
    expect(screen.getByText("ancla")).toBeInTheDocument();
    expect(screen.queryByText(/#x/)).toBeNull();
    expect(screen.getByText(/\(https:\/\/example\.com\)/)).toBeInTheDocument();
  });

  it("la variante por defecto no cambia: encabezados reales", () => {
    render(<MarkdownPreview source="## Contexto" />);
    expect(
      screen.getByRole("heading", { level: 2, name: "Contexto" }),
    ).toBeInTheDocument();
  });

  // Una línea de la salida mide como mucho 4 KiB: estos son los peores casos de ese tamaño.
  const pathological: [string, string][] = [
    ["citas anidadas", ">".repeat(4000)],
    ["listas anidadas", "- ".repeat(1300)],
    // Sin texto al final, «- - - …» es una línea horizontal; con él, 1 300 listas anidadas.
    ["listas anidadas con texto", `${"- ".repeat(1300)}x`],
    ["corchetes abiertos", "[".repeat(4096)],
    ["asteriscos", "*".repeat(4096)],
    [
      "tabla de 680 columnas (4 KiB)",
      `${"|a".repeat(680)}|\n${"|-".repeat(680)}|\n${"|b".repeat(680)}|`,
    ],
    [
      "tabla de 1 300 columnas",
      `${"|a".repeat(1300)}|\n${"|-".repeat(1300)}|\n${"|b".repeat(1300)}|`,
    ],
  ];
  it.each(pathological)(
    "Markdown patológico (%s): no lanza y termina pronto",
    (name, source) => {
      // Si el conversor desborda la pila, React lo registra y el texto cae a plano.
      const errors = vi
        .spyOn(console, "error")
        .mockImplementation(() => undefined);
      const start = performance.now();
      const { container } = render(
        <MarkdownPreview variant="chat" source={source} />,
      );
      const elapsed = performance.now() - start;
      const plain = container.querySelector(".markdown--plain") !== null;
      errors.mockRestore();
      console.info(
        `[markdown patológico] ${name}: ${elapsed.toFixed(0)} ms, ${String(container.querySelectorAll("*").length)} nodos${plain ? " (el render lanzó: texto plano)" : ""}`,
      );
      // Renderizado o en texto plano, pero siempre algo y sin tumbar el árbol.
      expect(container.querySelector(".markdown")).not.toBeNull();
      if (plain) expect(container).toHaveTextContent(source.slice(0, 50));
      // Margen amplio: lo que se vigila es que termine (no un bucle ni un cuelgue), no una
      // marca de tiempo; una máquina cargada (el CI) tarda varias veces más que una local.
      expect(elapsed).toBeLessThan(15_000);
    },
    30_000,
  );
});

describe("MarkdownPreview: un render que lanza", () => {
  it("cae a texto plano en cualquier variante y se recupera al cambiar el texto", () => {
    const errors = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    const deep = ">".repeat(4000);
    const view = render(
      <>
        <p>Resto de la vista</p>
        <MarkdownPreview source={deep} />
      </>,
    );
    errors.mockRestore();
    // Con otra pila (otro motor) puede no lanzar; si lanza, se ve el texto y nada se desmonta.
    expect(screen.getByText("Resto de la vista")).toBeInTheDocument();
    if (view.container.querySelector(".markdown--plain") !== null) {
      expect(
        view.container.querySelector(".markdown--plain"),
      ).toHaveTextContent(deep.slice(0, 100));
    }
    view.rerender(
      <>
        <p>Resto de la vista</p>
        <MarkdownPreview source="Texto **normal**" />
      </>,
    );
    expect(screen.getByText("normal").tagName).toBe("STRONG");
    expect(view.container.querySelector(".markdown--plain")).toBeNull();
  });
});
