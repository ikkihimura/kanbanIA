import type { AcpAgent } from "../../contracts/generated/AcpAgent";
import { ACP_AGENT_NAME, NOT_AVAILABLE } from "./runFormat";

/** Texto de una celda; `unverified` = deducido del código del adaptador, sin prueba real. */
interface Cell {
  text: string;
  unverified?: true;
}

interface Row {
  topic: string;
  values: Record<AcpAgent, Cell>;
}

/** Leyenda de la marca de lo no comprobado en real (se quitará al confirmarlo). */
export const UNVERIFIED_NOTE =
  "según el código del adaptador 2.5.0; sin comprobar en real";

const said = (text: string): Cell => ({ text });
const fromCode = (text: string): Cell => ({ text, unverified: true });

/**
 * Qué hace cada agente real dentro de la app (HU-021, CA-3). Solo lo comprobado: tokens,
 * coste y reanudación no se afirman para ninguno, y lo no probado se dice «no comprobado».
 * Texto, nunca color.
 */
export const AGENT_COMPARISON: readonly Row[] = [
  {
    topic: "Editar o ejecutar comandos con efectos",
    values: {
      claudeCode: said("Te pide permiso (Permitir una vez / Rechazar)."),
      codex: said("Te pide permiso (Permitir una vez / Rechazar)."),
      codexLocal: said("Como Codex: te pide permiso."),
      claudeCodeApiKey: said("Como Claude Code: te pide permiso."),
    },
  },
  {
    topic: "Leer archivos",
    values: {
      claudeCode: said(
        "Comandos de solo lectura dentro del worktree sin preguntar; para leer fuera del worktree pide permiso.",
      ),
      codex: said(
        "Lee sin preguntar, también fuera del worktree, salvo los datos de la app (fila siguiente).",
      ),
      codexLocal: said("Como Codex."),
      claudeCodeApiKey: said("Como Claude Code."),
    },
  },
  {
    topic: "Datos de Kanban IA (base, copias, descriptor del servicio)",
    values: {
      claudeCode: said(
        "En macOS, un sandbox del sistema le impide leerlos o modificarlos directamente, aunque apruebes el permiso; un comando aprobado podría lanzar procesos fuera del sandbox. En Windows no hay sandbox: podría leerlos.",
      ),
      codex: fromCode(
        "La app le da un perfil de permisos que su sandbox aplica a sus comandos (comprobado con «codex sandbox»; en la app, el modelo no intentó leerlos). Windows sin comprobar. Un comando que apruebes para salir del sandbox ya no queda limitado.",
      ),
      codexLocal: fromCode(
        "El mismo perfil de permisos que Codex; con el modelo local no se ha comprobado aparte.",
      ),
      claudeCodeApiKey: said(
        "Como Claude Code: el mismo sandbox en macOS; en Windows, sin sandbox.",
      ),
    },
  },
  {
    topic: "Al rechazar una escritura",
    values: {
      claudeCode: said("El agente sigue con su turno."),
      codex: said(
        "Su turno se detiene: Codex no admite «rechazar y continuar» al escribir archivos.",
      ),
      codexLocal: said("Como Codex: su turno se detiene."),
      claudeCodeApiKey: said("Como Claude Code: el agente sigue con su turno."),
    },
  },
  {
    topic: "Red",
    values: {
      claudeCode: said("No comprobado."),
      codex: fromCode("Pide permiso; sin permiso, su sandbox la bloquea."),
      codexLocal: said(
        "El modelo solo se consulta en tu equipo. Codex, por su cuenta, se conecta a github.com y a chatgpt.com para sus plugins (observado); la app no puede impedirlo.",
      ),
      claudeCodeApiKey: said("Como Claude Code: no comprobado."),
    },
  },
  {
    topic: "Tu configuración",
    values: {
      claudeCode: said(
        "No carga tus ajustes de Claude Code ni los del repositorio; usa tu sesión iniciada.",
      ),
      codex: said(
        "Usa una carpeta de Codex propia de la app, sin tu configuración, servidores MCP, reglas ni historial, sin tus skills (~/.agents) ni los plugins de tu cuenta; solo ve sus skills de sistema. No se lanza si el repositorio contiene .codex/.",
      ),
      codexLocal: said(
        "Otra carpeta propia de la app, solo para modelos locales y sin tu cuenta de Codex: no se lanza si contiene credenciales. No recibe subagentes del Equipo.",
      ),
      claudeCodeApiKey: said(
        "Como Claude Code, pero sin tu sesión iniciada: recibe la clave de API del llavero del sistema en su entorno (un comando que apruebes podría leerla).",
      ),
    },
  },
  {
    topic: "Quién paga",
    values: {
      claudeCode: said(
        "Tu sesión de Claude Code: puede consumir tu suscripción o tu saldo.",
      ),
      codex: said(
        "La sesión de la carpeta de Codex de la app: puede consumir tu suscripción o tu saldo de OpenAI.",
      ),
      codexLocal: said("Ningún proveedor: el modelo corre en tu equipo."),
      claudeCodeApiKey: said(
        "Tu clave de API de Anthropic: se cobra en tu cuenta de Anthropic, no en tu suscripción. La app pide al adaptador que no use una suscripción: si la clave no vale, el intento falla.",
      ),
    },
  },
  {
    topic: "Llamadas adicionales al modelo",
    values: {
      claudeCode: said("No comprobado."),
      codex: fromCode("Una, para poner título a la sesión."),
      codexLocal: said("No comprobado."),
      claudeCodeApiKey: said("No comprobado."),
    },
  },
  {
    topic: "Tokens y coste",
    values: {
      claudeCode: said(
        "Informa tokens y un coste estimado, que se guardan en el intento; el tope de gasto se aplica.",
      ),
      codex: said(
        `Informa tokens, pero no coste (${NOT_AVAILABLE}): el tope de gasto no se aplica.`,
      ),
      codexLocal: said(
        `Como Codex: tokens sí, coste no (${NOT_AVAILABLE}); el tope de gasto no se aplica.`,
      ),
      claudeCodeApiKey: said(
        "Como Claude Code: tokens y coste estimado. El tope de gasto es obligatorio: sin tope no se puede iniciar.",
      ),
    },
  },
  {
    topic: "Retomar una sesión",
    values: {
      claudeCode: said("No disponible en la app."),
      codex: said("No disponible en la app."),
      codexLocal: said("No disponible en la app."),
      claudeCodeApiKey: said("No disponible en la app."),
    },
  },
];

const AGENTS: readonly AcpAgent[] = [
  "claudeCode",
  "claudeCodeApiKey",
  "codex",
  "codexLocal",
];

/** Tabla accesible (cabeceras de fila y columna) con las diferencias entre agentes. */
export function AgentComparison() {
  return (
    // Con cuatro columnas, en una ventana estrecha la tabla se desplaza: la región se enfoca
    // para poder desplazarla con el teclado.
    <div
      className="agent-compare"
      role="region"
      aria-label="Comparación de agentes"
      tabIndex={0}
    >
      <table>
        <caption>Qué admite cada agente en la app</caption>
        <thead>
          <tr>
            <th scope="col">Aspecto</th>
            {AGENTS.map((agent) => (
              <th key={agent} scope="col">
                {ACP_AGENT_NAME[agent]}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {AGENT_COMPARISON.map((row) => (
            <tr key={row.topic}>
              <th scope="row">{row.topic}</th>
              {AGENTS.map((agent) => (
                <td key={agent}>
                  <CellText cell={row.values[agent]} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <p className="field__hint">
        <span aria-hidden="true">*</span> Dato {UNVERIFIED_NOTE}.
      </p>
    </div>
  );
}

/**
 * Celda con la marca «*» si no está comprobada en real. Para lectores de pantalla, la marca
 * se lee como la leyenda completa (no dependen de asociar el asterisco).
 */
function CellText({ cell }: { cell: Cell }) {
  if (!cell.unverified) return <>{cell.text}</>;
  return (
    <>
      {cell.text}
      <span aria-hidden="true"> *</span>
      <span className="visually-hidden"> ({UNVERIFIED_NOTE})</span>
    </>
  );
}
