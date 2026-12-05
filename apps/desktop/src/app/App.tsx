import { useCallback, useRef, useState } from "react";
import { AppInfoPanel } from "../features/app-info/AppInfoPanel";
import { BackupPanel } from "../features/backup/BackupPanel";
import { RetentionPanel } from "../features/runs/RetentionPanel";
import { RunSettingsWithAssistant } from "../features/runs/ConnectionAssistant";
import { CloseConfirmDialog } from "./CloseConfirmDialog";
import { GearIcon } from "./GearIcon";
import { SystemDialog, type SystemTab } from "./SystemDialog";
import { Workspace } from "../features/projects/Workspace";
import { StoragePanel } from "../features/storage-status/StoragePanel";
import { getStorageStatus } from "../shared/ipc/commands";
import { useIpcResource } from "../shared/ipc/useIpcResource";
import { ModalLayerProvider, useModalLayerHost } from "../shared/ui/ModalLayer";
import { useBlockExternalDrops } from "../shared/ui/useBlockExternalDrops";

export function App() {
  useBlockExternalDrops();
  const storage = useIpcResource(getStorageStatus);
  const ready =
    storage.state.status === "ready" && storage.state.data.status === "ready";
  // Tras restaurar una copia (o intentarlo), todo se vuelve a cargar desde la base vigente.
  const [generation, setGeneration] = useState(0);
  const [restoring, setRestoring] = useState(false);
  const [notice, setNotice] = useState("");
  const [systemOpen, setSystemOpen] = useState(false);
  const [systemTab, setSystemTab] = useState<SystemTab>("storage");
  const gearRef = useRef<HTMLButtonElement>(null);
  const backupProps = {
    onRestoring: setRestoring,
    onFinished: (message: string | null) => {
      setRestoring(false);
      setGeneration((g) => g + 1);
      storage.run(getStorageStatus, { keepData: true });
      if (message) setNotice(message);
    },
  };

  const closeSystem = useCallback(() => {
    setSystemOpen(false);
    // El foco vuelve al botón que abrió el diálogo (antes de que `inert` se retire, tras pintar).
    requestAnimationFrame(() => gearRef.current?.focus());
  }, []);

  // Si el almacenamiento deja de estar listo, el diálogo desaparece: que no vuelva a abrirse
  // solo cuando se recupere.
  const [wasReady, setWasReady] = useState(ready);
  if (ready !== wasReady) {
    setWasReady(ready);
    if (!ready) setSystemOpen(false);
  }
  const systemShown = ready && systemOpen;
  // Diálogos modales de las vistas (p. ej. la conversación de un agente, HU-033).
  const {
    api: modalApi,
    setContainer: setModalContainer,
    open: modalOpen,
  } = useModalLayerHost();

  return (
    <div className="shell">
      {/* Con un diálogo abierto (Sistema o uno de una vista), el resto no es interactivo. */}
      <div className="shell__app" inert={systemShown || modalOpen}>
        <header className="shell__header">
          <p className="shell__brand" aria-hidden="true">
            Kanban IA
            <span className="shell__cursor" />
          </p>
          {ready && (
            <button
              ref={gearRef}
              type="button"
              className="icon-button"
              aria-label="Sistema"
              title="Sistema"
              aria-haspopup="dialog"
              aria-expanded={systemOpen}
              onClick={() => {
                setSystemOpen(true);
              }}
            >
              <GearIcon />
            </button>
          )}
        </header>

        {/* Con el diálogo abierto, el aviso se muestra dentro de él (aquí sería inerte). */}
        <p
          role="status"
          className={notice && !systemShown ? "notice" : "visually-hidden"}
        >
          {!systemShown && notice && `✓ ${notice}`}
        </p>

        {/* Sin almacenamiento listo no se muestran datos: solo el estado y la opción de reintentar. */}
        {ready ? (
          // Durante la restauración no se puede interactuar: ninguna escritura llega a mitad.
          <div inert={restoring} aria-busy={restoring}>
            <ModalLayerProvider value={modalApi}>
              <Workspace key={generation} />
            </ModalLayerProvider>
          </div>
        ) : (
          <main className="view">
            <h1 className="view__title">Kanban IA</h1>
            <StoragePanel {...storage} />
            {storage.state.status === "ready" && (
              <BackupPanel canCreate={false} {...backupProps} />
            )}
          </main>
        )}
      </div>

      {/* Montado aunque esté cerrado: los paneles conservan borradores y su protección. */}
      {ready && (
        <SystemDialog
          open={systemShown}
          onClose={closeSystem}
          restoring={restoring}
          notice={notice}
          tab={systemTab}
          onTabChange={setSystemTab}
          panels={{
            storage: <StoragePanel {...storage} />,
            backups: <BackupPanel canCreate {...backupProps} />,
            runs: <RunSettingsWithAssistant key={generation} />,
            retention: <RetentionPanel key={generation} />,
            about: <AppInfoPanel />,
          }}
        />
      )}

      {/* Capa de diálogos de las vistas: fuera de la zona inerte y antes de la confirmación. */}
      <div className="shell__modals" ref={setModalContainer} />

      {/* El último: la confirmación de cierre queda por encima de cualquier diálogo. */}
      <CloseConfirmDialog />
    </div>
  );
}
