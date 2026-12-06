import { useCallback, useRef, useState } from "react";
import type { Project } from "../../contracts/generated/Project";
import { describeError, openProject } from "../../shared/ipc/commands";
import { LeaveConfirmDialog } from "../../shared/ui/LeaveConfirmDialog";
import {
  UnsavedScopeProvider,
  useUnsavedScope,
} from "../../shared/ui/useUnsavedChangesGuard";
import { BuildingView, type BuildingMode } from "../building/BuildingView";
import { ProjectList } from "./ProjectList";
import { StoryView, type OpenStoryOptions } from "../stories/StoryView";
import { TeamView } from "../team/TeamView";
import { ProjectView, type ProjectTab, type SettingsTab } from "./ProjectView";

type View =
  | { kind: "building" }
  | { kind: "list"; notice?: string }
  | { kind: "project"; project: Project; notice?: string }
  | { kind: "story"; project: Project; storyId: string; start?: boolean }
  | { kind: "team"; from: View };

/**
 * Navegación entre el edificio, la lista de proyectos, un proyecto, una historia y el Equipo.
 * La app arranca en el edificio (HU-034).
 */
export function Workspace() {
  const [view, setView] = useState<View>({ kind: "building" });
  // Dibujo o lista del edificio: se recuerda mientras dure la sesión.
  const [buildingMode, setBuildingMode] = useState<BuildingMode>("building");
  // Solo cuenta la última apertura pedida: clics rápidos no se aplican fuera de orden.
  const latestOpen = useRef(0);
  // La pestaña del proyecto se conserva al abrir una historia y volver.
  const [tab, setTab] = useState<ProjectTab>("board");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("stories");
  // Borradores del proyecto abierto (configuración): salir de él los perdería.
  const unsaved = useUnsavedScope();
  const [pendingLeave, setPendingLeave] = useState<{
    go: () => void;
    returnFocus: Element | null;
  } | null>(null);

  const open = useCallback((projectId: string, notice?: string) => {
    const ticket = ++latestOpen.current;
    openProject(projectId).then(
      (project) => {
        if (ticket === latestOpen.current)
          setView(
            notice
              ? { kind: "project", project, notice }
              : { kind: "project", project },
          );
      },
      (error: unknown) => {
        if (ticket !== latestOpen.current) return;
        setView({
          kind: "list",
          notice: `No se pudo abrir el proyecto: ${describeError(error)}`,
        });
      },
    );
  }, []);

  /** Abre una historia de un proyecto que aún no está abierto (desde el edificio). */
  const openStory = useCallback((projectId: string, storyId: string) => {
    const ticket = ++latestOpen.current;
    openProject(projectId).then(
      (project) => {
        if (ticket === latestOpen.current)
          setView({ kind: "story", project, storyId });
      },
      (error: unknown) => {
        if (ticket !== latestOpen.current) return;
        setView({
          kind: "list",
          notice: `No se pudo abrir el proyecto: ${describeError(error)}`,
        });
      },
    );
  }, []);

  const backToList = useCallback(() => {
    setView({ kind: "list" });
  }, []);

  /** Navegación que desmonta el proyecto o su pestaña: con borradores, pregunta antes. */
  function guardLeave(go: () => void) {
    if (view.kind === "project" && unsaved.dirty) {
      setPendingLeave({ go, returnFocus: document.activeElement });
    } else {
      go();
    }
  }

  const replaceProject = useCallback((project: Project) => {
    setView({ kind: "project", project });
  }, []);

  // Navegación principal; no aparece en la pantalla de una historia, que tiene su propia salida
  // protegida frente a cambios sin guardar.
  const nav = (current: "building" | "projects" | "team") => (
    <nav className="main-nav" aria-label="Secciones">
      <button
        type="button"
        className="main-nav__item"
        aria-current={current === "building" ? "page" : undefined}
        onClick={() => {
          if (view.kind !== "building") {
            guardLeave(() => {
              // Invalida una apertura de proyecto que siguiera en curso.
              latestOpen.current++;
              setView({ kind: "building" });
            });
          }
        }}
      >
        Edificio
      </button>
      <button
        type="button"
        className="main-nav__item"
        aria-current={current === "projects" ? "page" : undefined}
        onClick={() => {
          // Desde Equipo vuelve a donde estaba (proyecto o lista); desde el edificio, a la lista.
          if (view.kind === "team" && view.from.kind !== "building")
            setView(view.from);
          else if (current !== "projects") backToList();
        }}
      >
        Proyectos
      </button>
      <button
        type="button"
        className="main-nav__item"
        aria-current={current === "team" ? "page" : undefined}
        onClick={() => {
          if (view.kind !== "team") {
            guardLeave(() => {
              setView({ kind: "team", from: view });
            });
          }
        }}
      >
        Equipo
      </button>
    </nav>
  );

  return (
    <>
      {renderView()}
      {pendingLeave && (
        <LeaveConfirmDialog
          what="la configuración del proyecto"
          onStay={() => {
            const { returnFocus } = pendingLeave;
            setPendingLeave(null);
            if (returnFocus instanceof HTMLElement) returnFocus.focus();
          }}
          onLeave={() => {
            const { go } = pendingLeave;
            setPendingLeave(null);
            go();
          }}
        />
      )}
    </>
  );

  function renderView() {
    switch (view.kind) {
      case "building":
        return (
          <>
            {nav("building")}
            <BuildingView
              mode={buildingMode}
              onModeChange={setBuildingMode}
              onOpenProject={open}
              onOpenStory={openStory}
              onGoToProjects={backToList}
            />
          </>
        );
      case "team":
        return (
          <>
            {nav("team")}
            <TeamView />
          </>
        );
      case "list":
        return (
          <>
            {nav("projects")}
            {view.notice && (
              <p className="view panel__error" role="alert">
                {view.notice}
              </p>
            )}
            <ProjectList onOpen={open} />
          </>
        );
      case "project":
        return (
          <>
            {nav("projects")}
            <UnsavedScopeProvider value={unsaved.api}>
              <ProjectView
                project={view.project}
                notice={view.notice}
                tab={tab}
                onTabChange={(next) => {
                  if (next !== tab) {
                    guardLeave(() => {
                      setTab(next);
                    });
                  }
                }}
                settingsTab={settingsTab}
                onSettingsTabChange={setSettingsTab}
                onBack={() => {
                  guardLeave(backToList);
                }}
                onChanged={replaceProject}
                onOpenStory={(storyId, options?: OpenStoryOptions) => {
                  guardLeave(() => {
                    setView(
                      options?.start === true
                        ? {
                            kind: "story",
                            project: view.project,
                            storyId,
                            start: true,
                          }
                        : { kind: "story", project: view.project, storyId },
                    );
                  });
                }}
              />
            </UnsavedScopeProvider>
          </>
        );
      case "story":
        return (
          <StoryView
            key={view.storyId}
            projectId={view.project.id}
            storyId={view.storyId}
            startRequested={view.start === true}
            onBack={(notice) => {
              setView({ kind: "project", project: view.project, notice });
            }}
            onOpenStory={(storyId) => {
              setView({ kind: "story", project: view.project, storyId });
            }}
          />
        );
    }
  }
}
