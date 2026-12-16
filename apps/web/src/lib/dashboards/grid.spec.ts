import { describe, expect, it } from 'vitest';
import { clamp, nextSpot, readingOrder, settle, type Cell } from './grid.ts';

const cell = (id: string, x: number, y: number, w: number, h: number): Cell => ({
	id,
	x,
	y,
	w,
	h,
	text: { heading: id }
});

describe('the dashboard grid', () => {
	it('keeps cells inside the 12 columns', () => {
		expect(clamp(cell('a', 10, -2, 6, 20))).toMatchObject({ x: 6, y: 0, w: 6, h: 12 });
	});

	it('moves what a moved cell lands on down below it, and on down', () => {
		const cells = [cell('a', 0, 0, 6, 2), cell('b', 0, 2, 6, 2), cell('c', 6, 0, 6, 2)];
		// a grows to 4 rows: b goes under it; c, beside it, stays.
		const grown = cells.map((c) => (c.id === 'a' ? { ...c, h: 4 } : c));
		const out = settle(grown, 'a');
		expect(out.find((c) => c.id === 'b')).toMatchObject({ x: 0, y: 4 });
		expect(out.find((c) => c.id === 'c')).toMatchObject({ x: 6, y: 0 });
		// c moves onto a: a is pushed under c, and b under a.
		const moved = settle(
			out.map((c) => (c.id === 'c' ? { ...c, x: 0 } : c)),
			'c'
		);
		expect(moved.find((c) => c.id === 'a')).toMatchObject({ y: 2 });
		expect(moved.find((c) => c.id === 'b')).toMatchObject({ y: 6 });
	});

	it('adds below everything, and reads row by row', () => {
		const cells = [cell('a', 0, 0, 6, 2), cell('b', 6, 1, 6, 3)];
		expect(nextSpot(cells, 4, 2)).toEqual({ x: 0, y: 4, w: 4, h: 2 });
		expect(
			readingOrder([cell('x', 6, 0, 1, 1), cell('y', 0, 1, 1, 1), cell('z', 0, 0, 1, 1)]).map(
				(c) => c.id
			)
		).toEqual(['z', 'x', 'y']);
	});
});
