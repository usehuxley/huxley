import type { components } from '@usehuxley/api-client';

/** A dashboard's (or a page's) grid (ADR-134). */
export type Cell = components['schemas']['DashboardCell'];
export type DashboardSpec = Required<components['schemas']['DashboardSpec']>;

/** A spec from the API, with its defaults filled in. */
export const full = (s: components['schemas']['DashboardSpec']): DashboardSpec => ({
	range: s.range ?? 'last_30_days',
	cells: s.cells ?? []
});
export type LibraryWidget = components['schemas']['LibraryWidget'];
export type RenderedCell = components['schemas']['RenderedCell'];

export const COLUMNS = 12;
/** A row's height and the gap between cells, in pixels. */
export const ROW = 80;
export const GAP = 16;

const overlaps = (a: Cell, b: Cell) =>
	a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;

/** Keeps a cell inside the grid's columns, at row 0 or below. */
export function clamp(c: Cell): Cell {
	const w = Math.min(COLUMNS, Math.max(1, Math.round(c.w)));
	const h = Math.min(12, Math.max(1, Math.round(c.h)));
	const x = Math.min(COLUMNS - w, Math.max(0, Math.round(c.x)));
	const y = Math.max(0, Math.round(c.y));
	return { ...c, x, y, w, h };
}

/**
 * Settles the grid after `moved` changed: cells it now overlaps move down
 * below it, and those they then overlap after them, so nothing overlaps.
 * Others stay where they are (a free grid: gaps are kept).
 */
export function settle(cells: Cell[], moved: string): Cell[] {
	const out = cells.map((c) => ({ ...c }));
	const queue = [moved];
	for (let guard = 0; queue.length && guard < 500; guard++) {
		const id = queue.shift()!;
		const anchor = out.find((c) => c.id === id);
		if (!anchor) continue;
		for (const other of out) {
			if (other.id !== anchor.id && overlaps(anchor, other)) {
				other.y = anchor.y + anchor.h;
				queue.push(other.id);
			}
		}
	}
	return out;
}

/** Where a new cell of `w` × `h` goes: under everything, at the left. */
export function nextSpot(
	cells: Cell[],
	w: number,
	h: number
): { x: number; y: number; w: number; h: number } {
	const bottom = cells.reduce((m, c) => Math.max(m, c.y + c.h), 0);
	return { x: 0, y: bottom, w: Math.min(COLUMNS, w), h };
}

/** A fresh cell id. */
export function newId(cells: Cell[], prefix = 'c'): string {
	for (let n = cells.length + 1; ; n++) {
		const id = `${prefix}${n}`;
		if (!cells.some((c) => c.id === id)) return id;
	}
}

/** Its cells in reading order (row, then column). */
export const readingOrder = <T extends { x: number; y: number }>(cells: T[]): T[] =>
	[...cells].sort((a, b) => a.y - b.y || a.x - b.x);
