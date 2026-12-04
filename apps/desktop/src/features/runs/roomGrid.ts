/** Lado de una baldosa de la sala, en píxeles (coincide con el dibujo del suelo en CSS). */
export const TILE = 32;

export interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface Tile {
  col: number;
  row: number;
}

/** Rejilla de baldosas de la sala: `blocked[row * cols + col]`. */
export interface RoomGrid {
  cols: number;
  rows: number;
  blocked: boolean[];
}

/**
 * Rejilla de un suelo de `width` × `height` píxeles. Una baldosa queda bloqueada si la pisa un
 * obstáculo (muebles, personajes, textos), encogido `inset` píxeles para que rozar no bloquee.
 */
export function buildGrid(
  width: number,
  height: number,
  obstacles: readonly Rect[],
  inset = 4,
): RoomGrid {
  const cols = Math.max(0, Math.floor(width / TILE));
  const rows = Math.max(0, Math.floor(height / TILE));
  const blocked = Array<boolean>(cols * rows).fill(false);
  for (const o of obstacles) {
    const left = o.left + inset;
    const right = o.right - inset;
    const top = o.top + inset;
    const bottom = o.bottom - inset;
    if (right <= left || bottom <= top) continue;
    const c0 = Math.max(0, Math.floor(left / TILE));
    const c1 = Math.min(cols - 1, Math.floor((right - 1) / TILE));
    const r0 = Math.max(0, Math.floor(top / TILE));
    const r1 = Math.min(rows - 1, Math.floor((bottom - 1) / TILE));
    for (let r = r0; r <= r1; r++)
      for (let c = c0; c <= c1; c++) blocked[r * cols + c] = true;
  }
  return { cols, rows, blocked };
}

export function isFree(grid: RoomGrid, col: number, row: number): boolean {
  return (
    col >= 0 &&
    row >= 0 &&
    col < grid.cols &&
    row < grid.rows &&
    grid.blocked[row * grid.cols + col] === false
  );
}

const STEPS: readonly (readonly [number, number])[] = [
  [0, 1],
  [0, -1],
  [-1, 0],
  [1, 0],
];

/** Baldosa libre más cercana a la indicada (ella misma si está libre). */
export function nearestFree(
  grid: RoomGrid,
  col: number,
  row: number,
): Tile | null {
  let best: Tile | null = null;
  let bestDistance = Infinity;
  for (let r = 0; r < grid.rows; r++) {
    for (let c = 0; c < grid.cols; c++) {
      if (!isFree(grid, c, r)) continue;
      const distance = Math.abs(c - col) + Math.abs(r - row);
      if (distance < bestDistance) {
        best = { col: c, row: r };
        bestDistance = distance;
      }
    }
  }
  return best;
}

/**
 * Camino de baldosas libres (sin diagonales) desde `from` hasta `to`, sin incluir `from`. Si
 * `to` está ocupada o no se puede llegar, lleva a la baldosa alcanzable más cercana a ella.
 * Vacío = ya está lo más cerca posible.
 */
export function findPath(grid: RoomGrid, from: Tile, to: Tile): Tile[] {
  if (!isFree(grid, from.col, from.row)) return [];
  const start = from.row * grid.cols + from.col;
  const previous = new Map<number, number>([[start, start]]);
  const queue = [start];
  let best = start;
  let bestDistance = Math.abs(from.col - to.col) + Math.abs(from.row - to.row);
  for (let head = 0; head < queue.length && bestDistance > 0; head++) {
    const current = queue[head] ?? start;
    const col = current % grid.cols;
    const row = (current - col) / grid.cols;
    for (const [dc, dr] of STEPS) {
      const c = col + dc;
      const r = row + dr;
      const key = r * grid.cols + c;
      if (!isFree(grid, c, r) || previous.has(key)) continue;
      previous.set(key, current);
      queue.push(key);
      const distance = Math.abs(c - to.col) + Math.abs(r - to.row);
      if (distance < bestDistance) {
        best = key;
        bestDistance = distance;
      }
    }
  }
  const path: Tile[] = [];
  for (let key = best; key !== start; key = previous.get(key) ?? start) {
    const col = key % grid.cols;
    path.unshift({ col, row: (key - col) / grid.cols });
  }
  return path;
}
