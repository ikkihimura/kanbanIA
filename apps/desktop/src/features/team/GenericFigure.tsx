/** Tramos de la silueta genérica (16 × 16): cabeza, cuello y hombros. */
const GENERIC_ROWS: readonly { x: number; y: number; w: number; h: number }[] =
  [
    { x: 6, y: 2, w: 4, h: 1 },
    { x: 5, y: 3, w: 6, h: 4 },
    { x: 6, y: 7, w: 4, h: 1 },
    { x: 7, y: 8, w: 2, h: 1 },
    { x: 4, y: 9, w: 8, h: 1 },
    { x: 3, y: 10, w: 10, h: 6 },
  ];

/**
 * Personaje genérico: una silueta fija que no es el avatar de ningún agente del Equipo. Para
 * quien no tiene identidad propia (subagente genérico) o cuando el agente no se encuentra en
 * el Equipo. Siempre decorativa: quien la usa pone el nombre al lado como texto.
 */
export function GenericFigure({ size = 64 }: { size?: number }) {
  return (
    <svg
      className="generic-figure"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      shapeRendering="crispEdges"
      aria-hidden="true"
      data-testid="generic-figure"
    >
      {GENERIC_ROWS.map((row) => (
        <rect
          key={row.y}
          x={row.x}
          y={row.y}
          width={row.w}
          height={row.h}
          fill="currentColor"
        />
      ))}
    </svg>
  );
}
