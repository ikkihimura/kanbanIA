import { useCallback, useEffect, useRef, useState } from "react";
import { getStory } from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { LeaveConfirmDialog } from "../../shared/ui/LeaveConfirmDialog";
import { Tabs } from "../../shared/ui/Tabs";
import {
  UnsavedScopeProvider,
  useUnsavedScope,
} from "../../shared/ui/useUnsavedChangesGuard";
import { StoryTable } from "../runs/StoryTable";
import { StoryEditor } from "./StoryEditor";

type StoryTab = "table" | "story";

/** Intención con la que se abre una historia (HU-049). */
export interface OpenStoryOptions {
  /**
   * Llegar a la «Mesa» con el formulario «Empezar a trabajar» desplegado y el foco en la
   * indicación. Nunca inicia nada por sí solo.
   */
  start?: boolean;
}

interface Props {
  projectId: string;
  storyId: string;
  /** Volver al proyecto, opcionalmente con un aviso (p. ej. «Historia #3 guardada»). */
  onBack: (notice?: string) => void;
  onOpenStory: (storyId: string) => void;
  /** Se abrió con la intención de empezar a trabajar (atajo «Iniciar» del tablero). */
  startRequested?: boolean;
}

/**
 * Pantalla de una historia (HU-032): pestaña «Mesa» (quién trabaja en ella) y pestaña
 * «Historia» (el editor). Las dos siguen montadas: cambiar de pestaña no pierde el borrador
 * del editor ni pide confirmación; salir al proyecto desde la mesa con un borrador, sí.
 */
export function StoryView({
  projectId,
  storyId,
  onBack,
  onOpenStory,
  startRequested = false,
}: Props) {
  const [tab, setTab] = useState<StoryTab>("table");
  // Cada vuelta a la mesa la relee: en «Historia» se preparan, inician y cancelan intentos.
  const [tableEpoch, setTableEpoch] = useState(0);
  const unsaved = useUnsavedScope();
  // Conversación de un personaje abierta (diálogo modal de la mesa): el resto queda inerte.
  const [conversationOpen, setConversationOpen] = useState(false);
  const [confirmLeave, setConfirmLeave] = useState<Element | null | false>(
    false,
  );

  const load = useCallback(
    () => getStory(projectId, storyId),
    [projectId, storyId],
  );
  // Solo para el título de la mesa; el editor lee y guarda la historia por su cuenta.
  const story = useIpcResource(load);
  const reloadStory = story.run;
  // Aceptada o archivada: la mesa no ofrece empezar (el núcleo lo rechazaría).
  const closed =
    story.state.status !== "ready"
      ? null
      : story.state.data.acceptedAt !== null
        ? "accepted"
        : story.state.data.archivedAt !== null
          ? "archived"
          : null;

  // Al abrir la historia el foco va a su título (el del editor está en la pestaña oculta).
  const titleRef = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  return (
    <div className="story-view">
      <div className="story-view__content" inert={conversationOpen}>
        <Tabs<StoryTab>
          label="Vistas de la historia"
          idPrefix="story-view"
          selected={tab}
          onSelect={(next) => {
            if (next === tab) return;
            setTab(next);
            if (next === "table") {
              setTableEpoch((n) => n + 1);
              reloadStory(load, { keepData: true });
            }
          }}
          keepMounted
          tabs={[
            {
              key: "table",
              label: "Mesa",
              content: (
                <main className="view">
                  <nav aria-label="Navegación">
                    <button
                      type="button"
                      className="link-button"
                      onClick={() => {
                        if (unsaved.dirty)
                          setConfirmLeave(document.activeElement);
                        else onBack();
                      }}
                    >
                      ← Proyecto
                    </button>
                  </nav>
                  <header className="view__header">
                    <h1 className="view__title" ref={titleRef} tabIndex={-1}>
                      {story.state.status === "ready" ? (
                        <>
                          <span className="story-number">
                            #{story.state.data.number}
                          </span>{" "}
                          {story.state.data.title}
                        </>
                      ) : (
                        "Historia"
                      )}
                    </h1>
                  </header>
                  {/* En el ámbito de borradores: la indicación sin enviar cuenta al salir. */}
                  <UnsavedScopeProvider value={unsaved.api}>
                    <StoryTable
                      projectId={projectId}
                      storyId={storyId}
                      visible={tab === "table"}
                      refreshSignal={tableEpoch}
                      onConversationOpenChange={setConversationOpen}
                      startRequested={startRequested}
                      closed={closed}
                    />
                  </UnsavedScopeProvider>
                </main>
              ),
            },
            {
              key: "story",
              label: "Historia",
              content: (
                <UnsavedScopeProvider value={unsaved.api}>
                  <StoryEditor
                    projectId={projectId}
                    storyId={storyId}
                    onBack={onBack}
                    onOpenStory={onOpenStory}
                  />
                </UnsavedScopeProvider>
              ),
            },
          ]}
        />
      </div>
      {confirmLeave !== false && (
        <LeaveConfirmDialog
          what="la historia"
          onStay={() => {
            const returnFocus = confirmLeave;
            setConfirmLeave(false);
            if (returnFocus instanceof HTMLElement) returnFocus.focus();
          }}
          onLeave={() => {
            setConfirmLeave(false);
            onBack();
          }}
        />
      )}
    </div>
  );
}
