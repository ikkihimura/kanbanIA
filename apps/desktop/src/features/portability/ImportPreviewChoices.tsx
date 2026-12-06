import { useId } from "react";
import type { ImportAction } from "../../contracts/generated/ImportAction";
import type { ImportItem } from "../../contracts/generated/ImportItem";
import type { ImportPreview } from "../../contracts/generated/ImportPreview";
import type { ImportResolution } from "../../contracts/generated/ImportResolution";
import type { ResolutionChoice } from "../../contracts/generated/ResolutionChoice";

/**
 * Piezas de la vista previa de una importación, compartidas por «Importar paquete» (HU-010)
 * y la planificación del repositorio (HU-050): etiquetas de cada acción, avisos, elección en
 * conflictos y la lista de elementos.
 */
export const ACTION_LABEL: Record<ImportAction, string> = {
  create: "Se crea",
  update: "Se actualiza con el paquete",
  unchanged: "Sin cambios",
  keep_local: "Se conserva lo local (más reciente)",
  conflict: "Conflicto: elige",
};

const ACTION_ORDER: readonly ImportAction[] = [
  "create",
  "update",
  "conflict",
  "keep_local",
  "unchanged",
];

export type Choices = Readonly<Record<string, ResolutionChoice>>;

export function conflictsOf(preview: ImportPreview | null): ImportItem[] {
  return preview?.items.filter((i) => i.action === "conflict") ?? [];
}

export function allResolved(conflicts: ImportItem[], choices: Choices) {
  return conflicts.every((c) => choices[c.id] !== undefined);
}

export function resolutionsFor(
  conflicts: ImportItem[],
  choices: Choices,
): ImportResolution[] {
  return conflicts.flatMap((c) => {
    const choice = choices[c.id];
    return choice ? [{ id: c.id, choice }] : [];
  });
}

/** «Se crea: 1 · Sin cambios: 1», en el orden fijo de las acciones. */
export function summarizeActions(items: ImportItem[]): string {
  const counts = items.reduce<Partial<Record<ImportAction, number>>>(
    (acc, item) => ({ ...acc, [item.action]: (acc[item.action] ?? 0) + 1 }),
    {},
  );
  return ACTION_ORDER.filter((a) => counts[a])
    .map((a) => `${ACTION_LABEL[a]}: ${String(counts[a])}`)
    .join(" · ");
}

interface Props {
  preview: ImportPreview;
  choices: Choices;
  onChoose: (id: string, choice: ResolutionChoice) => void;
}

/** Avisos, una elección por conflicto y la lista desplegable de elementos. */
export function ImportPreviewChoices({ preview, choices, onChoose }: Props) {
  return (
    <>
      {preview.warnings.length > 0 && (
        <ul className="import-preview__warnings">
          {preview.warnings.map((w) => (
            <li key={w}>{w}</li>
          ))}
        </ul>
      )}

      {conflictsOf(preview).map((item) => (
        <ConflictChoice
          key={item.id}
          item={item}
          value={choices[item.id]}
          onChange={(choice) => {
            onChoose(item.id, choice);
          }}
        />
      ))}

      <details>
        <summary>Ver los {preview.items.length} elementos</summary>
        <ul className="item-list">
          {preview.items.map((item) => (
            <li key={item.id} className="import-preview__item">
              <span>{item.label}</span>
              <span className="item-list__meta">
                {ACTION_LABEL[item.action]}
              </span>
            </li>
          ))}
        </ul>
      </details>
    </>
  );
}

function ConflictChoice({
  item,
  value,
  onChange,
}: {
  item: ImportItem;
  value: ResolutionChoice | undefined;
  onChange: (choice: ResolutionChoice) => void;
}) {
  const name = useId();
  const kind = item.kind === "story" ? "Historia" : "Épica";
  return (
    <fieldset className="field import-preview__conflict">
      <legend>
        Conflicto en {kind.toLowerCase()} {item.label}: cambió aquí y en el
        paquete
      </legend>
      <label className="checkbox">
        <input
          type="radio"
          name={name}
          checked={value === "local"}
          onChange={() => {
            onChange("local");
          }}
        />
        Conservar la versión local
        {item.localLabel ? ` (${item.localLabel})` : ""}
      </label>
      <label className="checkbox">
        <input
          type="radio"
          name={name}
          checked={value === "package"}
          onChange={() => {
            onChange("package");
          }}
        />
        Usar la del paquete ({item.label})
      </label>
    </fieldset>
  );
}
