import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import type { RunConversationEntry } from "../../contracts/generated/RunConversationEntry";
import { describeError, getRunConversation } from "../../shared/ipc/commands";
import { formatDateTime, formatTime } from "../../shared/ui/format";
import {
  MarkdownBoundary,
  MarkdownPreview,
} from "../../shared/ui/MarkdownPreview";
import { OUTPUT_POLL_MS } from "./RunOutputPanel";
import { useRunActivity } from "./useRunActivity";

interface Props {
  projectId: string;
  runId: string;
  runNumber: number;
  /** 0 = coordinador; n = subagente con ese `index`. */
  participant: number;
  /** Nombre con el que figura en la mesa. */
  name: string;
  /**
   * «Subagente n» cuando el nombre es el de un agente del Equipo: esa identidad es la que el
   * subagente declara, y el título lo deja a la vista.
   */
  seatLabel: string | null;
  /** El intento está en marcha: se piden las líneas nuevas con cada aviso y por intervalo. */
  live: boolean;
  /** La salida del intento se eliminó en una limpieza: no hay conversación que leer. */
  outputRemovedAt: string | null;
  onClose: () => void;
}

/** Margen (px) para considerar que la persona está al final de la conversación. */
const BOTTOM_SLACK_PX = 24;

/**
 * Tope de líneas en memoria: un agente hablador no hace crecer el diálogo sin límite. Lo que
 * se descarta se vuelve a pedir («Cargar anteriores» o «Ir a lo más reciente»).
 */
export const MAX_LOADED_ENTRIES = 500;

type Status =
  { kind: "loading" } | { kind: "ready" } | { kind: "error"; message: string };

interface Conversation {
  entries: RunConversationEntry[];
  /** Cursor para pedir las anteriores a la más vieja cargada; `null` = no hay más. */
  olderCursor: string | null;
  earlierDropped: boolean;
  /**
   * Al cargar anteriores se superó el tope y se soltaron las líneas más recientes: lo mostrado
   * ya no llega al final, así que no se le añaden líneas nuevas hasta volver a lo reciente.
   */
  detached: boolean;
}

const EMPTY: Conversation = {
  entries: [],
  olderCursor: null,
  earlierDropped: false,
  detached: false,
};

/** Conserva las `MAX_LOADED_ENTRIES` más recientes; las anteriores se pueden volver a pedir. */
function keepNewest(conversation: Conversation): Conversation {
  if (conversation.entries.length <= MAX_LOADED_ENTRIES) return conversation;
  const entries = conversation.entries.slice(-MAX_LOADED_ENTRIES);
  // El cursor de una línea sirve para pedir las anteriores a ella.
  return { ...conversation, entries, olderCursor: entries[0]?.cursor ?? null };
}

/**
 * Conversación de un participante de un intento (HU-033), de solo lectura: lo que el agente
 * reportó, en orden, como un chat, con las indicaciones que le envió la persona (HU-048)
 * como «Tú». No hay ningún campo ni acción hacia el agente: las indicaciones se escriben en
 * la Mesa.
 *
 * Todo el contenido es dato no confiable: los mensajes pasan por `MarkdownPreview` (sin HTML,
 * sin enlaces navegables ni imágenes) y el resto es texto plano.
 *
 * Se piden las últimas líneas y, mientras el intento corre, se vuelven a pedir y se fusionan
 * por `cursor`. Las anteriores se cargan a petición con el cursor de la más vieja.
 */
export function RunConversationDialog({
  projectId,
  runId,
  runNumber,
  participant,
  name,
  seatLabel,
  live,
  outputRemovedAt,
  onClose,
}: Props) {
  const id = useId();
  const removed = outputRemovedAt !== null;
  const [conversation, setConversation] = useState<Conversation>(EMPTY);
  const [status, setStatus] = useState<Status>(
    removed ? { kind: "ready" } : { kind: "loading" },
  );
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [older, setOlder] = useState<
    { kind: "idle" } | { kind: "loading" } | { kind: "error"; message: string }
  >({ kind: "idle" });

  const dialogRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  // Sigue al final salvo que la persona haya subido a leer.
  const follow = useRef(true);
  // Al anteponer líneas: altura y posición previas, para no mover lo que se estaba leyendo.
  const anchor = useRef<{ height: number; top: number } | null>(null);
  const alive = useRef(true);
  const fetching = useRef(false);
  const focusScrollNext = useRef(false);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  /**
   * Pide las últimas líneas y añade las que no estaban, sin duplicar ni reordenar. Si no llega
   * nada nuevo, el estado no cambia (nada se vuelve a renderizar). `reset` sustituye lo
   * mostrado por la última página.
   */
  const fetchLatest = useCallback(
    (mode: "initial" | "merge" | "reset") => {
      if (fetching.current) return;
      fetching.current = true;
      getRunConversation(projectId, runId, participant).then(
        (page) => {
          fetching.current = false;
          if (!alive.current) return;
          if (mode === "reset") follow.current = true;
          setConversation((prev) => {
            const fromPage = keepNewest({
              entries: page.entries,
              olderCursor: page.olderCursor,
              earlierDropped: page.earlierDropped,
              detached: false,
            });
            if (mode === "reset") return fromPage;
            if (prev.detached) return prev;
            if (prev.entries.length === 0)
              return page.entries.length === 0 &&
                prev.olderCursor === page.olderCursor &&
                prev.earlierDropped === page.earlierDropped
                ? prev
                : fromPage;
            const known = new Set(prev.entries.map((e) => e.cursor));
            const fresh = page.entries.filter((e) => !known.has(e.cursor));
            if (fresh.length === 0) return prev;
            // Sin ninguna línea en común hay un hueco entre lo cargado y lo nuevo (más de una
            // página entre dos lecturas): se muestra la página nueva y lo anterior se vuelve a
            // pedir con «Cargar anteriores», en vez de enseñar una conversación con saltos.
            if (fresh.length === page.entries.length) return fromPage;
            // Las líneas ya cargadas conservan su identidad: solo se renderizan las nuevas.
            return keepNewest({
              ...prev,
              entries: [...prev.entries, ...fresh],
            });
          });
          setStatus((s) => (s.kind === "ready" ? s : { kind: "ready" }));
          setRefreshError(null);
        },
        (error: unknown) => {
          fetching.current = false;
          if (!alive.current) return;
          if (mode === "initial")
            setStatus({ kind: "error", message: describeError(error) });
          else setRefreshError(describeError(error));
        },
      );
    },
    [projectId, runId, participant],
  );

  // Lectura inicial (una sola; con la salida eliminada no hay nada que pedir).
  useEffect(() => {
    if (!removed) fetchLatest("initial");
  }, [removed, fetchLatest]);

  const detached = conversation.detached;
  const refresh = useCallback(() => {
    if (status.kind === "ready" && !removed && !detached) fetchLatest("merge");
  }, [status.kind, removed, detached, fetchLatest]);

  useRunActivity(runId, () => {
    if (live) refresh();
  });
  // Respaldo de los avisos mientras corre; un intento terminado no se relee.
  useEffect(() => {
    if (!live) return;
    const timer = setInterval(refresh, OUTPUT_POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [live, refresh]);
  // Al terminar el intento, una última lectura recoge las líneas finales.
  const wasLive = useRef(live);
  useEffect(() => {
    if (wasLive.current && !live) refresh();
    wasLive.current = live;
  }, [live, refresh]);

  function loadOlder() {
    const before = conversation.olderCursor;
    if (before === null || older.kind === "loading") return;
    setOlder({ kind: "loading" });
    getRunConversation(projectId, runId, participant, before).then(
      (page) => {
        if (!alive.current) return;
        const el = scrollRef.current;
        if (el) anchor.current = { height: el.scrollHeight, top: el.scrollTop };
        // Si ya no quedan anteriores, el botón desaparece: el foco pasa a la conversación.
        focusScrollNext.current = page.olderCursor === null;
        setConversation((prev) => {
          const known = new Set(prev.entries.map((e) => e.cursor));
          const merged = [
            ...page.entries.filter((e) => !known.has(e.cursor)),
            ...prev.entries,
          ];
          // Por encima del tope se sueltan las más recientes (la persona está leyendo lo
          // antiguo) y la conversación deja de seguir al intento hasta volver a lo reciente.
          const over = merged.length > MAX_LOADED_ENTRIES;
          return {
            entries: over ? merged.slice(0, MAX_LOADED_ENTRIES) : merged,
            olderCursor: page.olderCursor,
            earlierDropped: page.earlierDropped,
            detached: prev.detached || over,
          };
        });
        setOlder({ kind: "idle" });
      },
      (error: unknown) => {
        if (alive.current)
          setOlder({ kind: "error", message: describeError(error) });
      },
    );
  }

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (anchor.current !== null) {
      el.scrollTop =
        el.scrollHeight - anchor.current.height + anchor.current.top;
      anchor.current = null;
    } else if (follow.current) {
      el.scrollTop = el.scrollHeight;
    }
    if (focusScrollNext.current) {
      focusScrollNext.current = false;
      el.focus();
    }
  }, [conversation]);

  // Al abrir, el foco va al título del diálogo.
  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  // Escape en todo el documento: el foco puede estar en la zona desplazable o en el título.
  useEffect(() => {
    function onKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key !== "Escape") return;
      // Una confirmación abierta (cerrar la ventana, salir con cambios) gestiona su Escape:
      // este diálogo no se cierra por debajo de ella.
      const inConfirm =
        event.target instanceof Element &&
        event.target.closest('[role="alertdialog"]') !== null;
      if (inConfirm || document.querySelector('[role="alertdialog"]') !== null)
        return;
      onClose();
    }
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  const { entries } = conversation;
  const anyCut = entries.some((e) => e.cut);

  return (
    <div className="modal-backdrop">
      <div
        ref={dialogRef}
        className="modal modal--conversation panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-note`}
        onKeyDown={(event) => {
          if (event.key === "Tab") keepFocusInside(event);
        }}
      >
        <header className="modal__header">
          <h2
            id={`${id}-title`}
            className="panel__title"
            ref={titleRef}
            tabIndex={-1}
          >
            Conversación de {name}
            {seatLabel !== null && ` · ${seatLabel}`} · Intento #{runNumber}
          </h2>
          <button
            type="button"
            className="button button--secondary"
            onClick={onClose}
          >
            Cerrar
          </button>
        </header>
        <p id={`${id}-note`} className="field__hint">
          Solo lectura. Los mensajes, las herramientas y el plan son lo que el
          agente reporta, sin comprobar; las líneas «Permiso» incluyen la
          respuesta que registró la app.
          {seatLabel !== null &&
            " La identidad de un subagente es la que él declara."}
          {live &&
            !removed &&
            " Se actualiza sola mientras el intento está en marcha."}
        </p>

        <div className="chat__body">
          {removed && (
            <p className="chat__notice">
              La salida de este intento se eliminó al limpiar (
              {formatDateTime(outputRemovedAt)}): ya no se puede leer su
              conversación.
            </p>
          )}
          {status.kind === "loading" && (
            <p className="panel__muted" role="status">
              Cargando conversación…
            </p>
          )}
          {status.kind === "error" && (
            <div role="alert" className="panel__error">
              <p>No se pudo leer la conversación: {status.message}</p>
              <button
                type="button"
                className="button"
                onClick={() => {
                  setStatus({ kind: "loading" });
                  fetchLatest("initial");
                }}
              >
                Reintentar
              </button>
            </div>
          )}
          {status.kind === "ready" && !removed && (
            <>
              {refreshError !== null && (
                <div role="alert" className="panel__error">
                  <p>
                    No se pudieron leer las líneas nuevas: {refreshError} Se
                    muestra lo último que se leyó.
                  </p>
                  <button
                    type="button"
                    className="button"
                    onClick={() => {
                      fetchLatest("merge");
                    }}
                  >
                    Reintentar
                  </button>
                </div>
              )}
              {anyCut && (
                <p className="field__hint">
                  Algunas líneas superaban 4 KiB y se muestran cortadas
                  (marcadas «[cortada]»).
                </p>
              )}
              {entries.length === 0 ? (
                <p className="chat__notice">
                  Todavía no hay nada de este participante.
                </p>
              ) : (
                // Región desplazable: con tabIndex se puede recorrer con el teclado.
                <div
                  className="chat__scroll"
                  role="region"
                  aria-label={`Líneas de la conversación de ${name}`}
                  tabIndex={0}
                  ref={scrollRef}
                  onScroll={(event) => {
                    const el = event.currentTarget;
                    follow.current =
                      el.scrollHeight - el.scrollTop - el.clientHeight <=
                      BOTTOM_SLACK_PX;
                  }}
                >
                  {conversation.olderCursor !== null ? (
                    <div className="chat__older">
                      <button
                        type="button"
                        className="button button--secondary"
                        disabled={older.kind === "loading"}
                        aria-busy={older.kind === "loading"}
                        onClick={loadOlder}
                      >
                        {older.kind === "loading"
                          ? "Cargando anteriores…"
                          : "Cargar anteriores"}
                      </button>
                      {older.kind === "error" && (
                        <p role="alert" className="panel__error">
                          No se pudieron leer las anteriores: {older.message}
                        </p>
                      )}
                    </div>
                  ) : (
                    <p className="chat__start">
                      {conversation.earlierDropped
                        ? "La salida más antigua se descartó por tamaño: la conversación empieza en lo que se conserva."
                        : "Inicio de la conversación."}
                    </p>
                  )}
                  <ol role="list" className="chat__list">
                    {entries.map((entry) => (
                      <Entry key={entry.cursor} entry={entry} />
                    ))}
                  </ol>
                  {conversation.detached && (
                    <div className="chat__older">
                      <p className="chat__start">
                        Se muestran líneas antiguas: las más recientes no están
                        cargadas.
                      </p>
                      <button
                        type="button"
                        className="button button--secondary"
                        onClick={() => {
                          fetchLatest("reset");
                        }}
                      >
                        Ir a lo más reciente
                      </button>
                    </div>
                  )}
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}

/** Hora local de una línea; un instante imposible no se muestra. */
function entryTime(atMs: number): string | null {
  const date = new Date(atMs);
  return Number.isNaN(date.getTime()) ? null : formatTime(date.toISOString());
}

/**
 * Una línea. Con `memo`, una relectura que añade líneas solo renderiza las nuevas: las ya
 * cargadas conservan su objeto y no vuelven a pasar por el analizador de Markdown.
 */
const Entry = memo(function Entry({ entry }: { entry: RunConversationEntry }) {
  const time = entryTime(entry.atMs);
  return (
    <li className={`chat__entry chat__entry--${entry.kind}`}>
      <EntryContent entry={entry} />
      <span className="chat__meta">
        {entry.cut && <span className="chat__cut">[cortada] </span>}
        {time}
      </span>
    </li>
  );
});

function EntryContent({ entry }: { entry: RunConversationEntry }) {
  switch (entry.kind) {
    case "message":
      return (
        <div className="chat__bubble">
          {/* Rótulo visible: el texto de dentro no puede hacerse pasar por la app. */}
          <span className="chat__label">Mensaje del agente</span>
          {entry.text.trim() === "" ? (
            <span className="chat__plain">(mensaje vacío)</span>
          ) : (
            // Si el Markdown no se puede renderizar, el mensaje cae a texto plano.
            <MarkdownBoundary source={entry.text}>
              <MarkdownPreview source={entry.text} variant="chat" />
            </MarkdownBoundary>
          )}
        </div>
      );
    case "instruction":
      // Indicación de la persona al coordinador (HU-048): texto plano, nunca Markdown.
      return (
        <div className="chat__bubble chat__bubble--user">
          <span className="chat__label chat__label--user">
            Tú · Indicación
            {entry.instruction !== null && ` #${String(entry.instruction)}`}
          </span>
          <p className="chat__plain">{entry.text}</p>
        </div>
      );
    case "tool":
      return (
        <p className="chat__row">
          <span className="chat__label">Herramienta</span>{" "}
          <span className="chat__plain">{entry.text}</span>
        </p>
      );
    case "plan":
      return (
        <div className="chat__plan">
          <span className="chat__label">Plan</span>
          <p className="chat__plain">{entry.text}</p>
        </div>
      );
    case "permission":
      return (
        <p className="chat__row">
          <strong className="chat__label chat__label--permission">
            Permiso
          </strong>{" "}
          <span className="chat__plain">{entry.text}</span>
        </p>
      );
    case "thought":
      return (
        <p className="chat__row">
          <span className="chat__label">(pensando…)</span>
          {entry.text.trim() !== "" && (
            <>
              {" "}
              <span className="chat__plain">{entry.text}</span>
            </>
          )}
        </p>
      );
    default:
      // El núcleo no envía otros tipos; si llegara uno, se muestra como texto plano.
      return (
        <p className="chat__row">
          <span className="chat__plain">{entry.text}</span>
        </p>
      );
  }
}

const FOCUSABLE = [
  "button:not(:disabled)",
  '[tabindex]:not([tabindex="-1"])',
].join(", ");

/** Ciclo de tabulación dentro del diálogo, aunque el entorno no respete `inert`. */
export function keepFocusInside(event: KeyboardEvent<HTMLElement>) {
  const focusable = Array.from(
    event.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE),
  );
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (!first || !last) return;
  const active = document.activeElement;
  const inside = focusable.some((el) => el === active);
  if (event.shiftKey && (active === first || !inside)) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && active === last) {
    event.preventDefault();
    first.focus();
  }
}
