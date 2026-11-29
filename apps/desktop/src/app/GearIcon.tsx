/** Engranaje pixelado (16×16) para el botón de «Sistema». Decorativo: el botón lleva el nombre. */
export function GearIcon() {
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 16 16"
      aria-hidden="true"
      focusable="false"
      shapeRendering="crispEdges"
      fill="currentColor"
    >
      {/* Dientes */}
      <rect x="7" y="0" width="2" height="3" />
      <rect x="7" y="13" width="2" height="3" />
      <rect x="0" y="7" width="3" height="2" />
      <rect x="13" y="7" width="3" height="2" />
      <rect x="2" y="2" width="2" height="2" />
      <rect x="12" y="2" width="2" height="2" />
      <rect x="2" y="12" width="2" height="2" />
      <rect x="12" y="12" width="2" height="2" />
      {/* Corona con hueco central */}
      <path
        fillRule="evenodd"
        d="M5 3h6v1h1v1h1v6h-1v1h-1v1H5v-1H4v-1H3V5h1V4h1V3zm1 4v2h1v1h2V9h1V7H9V6H7v1H6z"
      />
    </svg>
  );
}
