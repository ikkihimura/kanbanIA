import { Component, type ReactNode } from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

/**
 * Vista previa segura de Markdown escrito por el usuario o por agentes (dato no confiable):
 * - `react-markdown` crea elementos React; nunca usa `innerHTML`. `skipHtml` descarta el HTML
 *   crudo (`<script>`, `<img onerror>`…) en lugar de mostrarlo o ejecutarlo.
 * - Los enlaces no navegan (sacarían la ventana de la app); se muestran con su destino.
 * - Las imágenes no se cargan (privacidad: una URL remota revelaría actividad); se muestra su texto.
 */
const components: Components = {
  a: ({ children, href }) => (
    <span className="md-link" title={href ?? undefined}>
      {children}
      {href ? <span className="md-link__href"> ({href})</span> : null}
    </span>
  ),
  img: ({ alt }) => (
    <span className="md-image">[imagen{alt ? `: ${alt}` : ""}]</span>
  ),
};

/**
 * Variante para texto de agentes dentro de un chat (HU-033): además de lo anterior, el mensaje
 * no puede imitar la estructura de la app ni traer controles.
 * - Los encabezados son párrafos en negrita (ningún `h1`–`h6` real).
 * - Las listas de tareas muestran «[x]»/«[ ]» como texto (ningún `input`).
 * - Las notas al pie no llevan `id` (varios mensajes repetirían los mismos) y los enlaces
 *   internos (`#…`) se quedan en su texto.
 */
const heading: Components["h1"] = ({ children }) => (
  <p className="md-heading">
    <strong>{children}</strong>
  </p>
);

const chatComponents: Components = {
  ...components,
  a: ({ children, href }) =>
    href?.startsWith("#") ? (
      <span>{children}</span>
    ) : (
      <span className="md-link" title={href ?? undefined}>
        {children}
        {href ? <span className="md-link__href"> ({href})</span> : null}
      </span>
    ),
  h1: heading,
  h2: heading,
  h3: heading,
  h4: heading,
  h5: heading,
  h6: heading,
  input: ({ checked }) => <span>{checked ? "[x]" : "[ ]"}</span>,
  li: ({ children, className }) => <li className={className}>{children}</li>,
  sup: ({ children }) => <sup>{children}</sup>,
  section: ({ children, className }) => (
    <div className={className}>{children}</div>
  ),
};

const chatRehypeOptions = { footnoteLabel: "Notas al pie" };

/**
 * Si el render del Markdown lanza (p. ej. un anidamiento tan profundo que desborda la pila del
 * conversor), el texto se muestra tal cual: un texto no confiable nunca desmonta la app. Al
 * cambiar el texto se vuelve a intentar.
 */
export class MarkdownBoundary extends Component<
  { source: string; children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };

  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }

  override componentDidUpdate(previous: { source: string }): void {
    if (previous.source !== this.props.source && this.state.failed)
      this.setState({ failed: false });
  }

  override render(): ReactNode {
    return this.state.failed ? (
      <p className="markdown markdown--plain">{this.props.source}</p>
    ) : (
      this.props.children
    );
  }
}

interface Props {
  source: string;
  /** `chat`: texto de un agente en una conversación (sin encabezados, controles ni ids). */
  variant?: "document" | "chat";
}

export function MarkdownPreview({ source, variant = "document" }: Props) {
  if (source.trim() === "") {
    return <p className="panel__muted">Sin descripción.</p>;
  }
  const chat = variant === "chat";
  return (
    <MarkdownBoundary source={source}>
      <div className="markdown">
        <Markdown
          remarkPlugins={[remarkGfm]}
          skipHtml
          components={chat ? chatComponents : components}
          remarkRehypeOptions={chat ? chatRehypeOptions : undefined}
        >
          {source}
        </Markdown>
      </div>
    </MarkdownBoundary>
  );
}
