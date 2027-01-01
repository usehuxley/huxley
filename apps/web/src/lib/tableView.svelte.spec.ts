import { describe, expect, it } from 'vitest';
import { compareCells, nextSort, TableView } from '@usehuxley/ui';

describe('compareCells', () => {
	it('orders numbers in text by value, and ignores case', () => {
		expect(compareCells('PC-9', 'PC-10')).toBeLessThan(0);
		expect(compareCells('acme', 'Acme')).toBe(0);
	});
	it('keeps blanks last in both directions', () => {
		for (const d of ['asc', 'desc'] as const) {
			expect([null, 2, '', 1].toSorted((a, b) => compareCells(a, b, d)).slice(2)).toEqual([
				null,
				''
			]);
			expect(compareCells(NaN, 0, d)).toBeGreaterThan(0);
		}
	});
});

it('sorts ascending, descending, then not at all', () => {
	const a = nextSort('name', { key: null, direction: 'asc' });
	const b = nextSort('name', a);
	expect([a, b, nextSort('name', b)]).toEqual([
		{ key: 'name', direction: 'asc' },
		{ key: 'name', direction: 'desc' },
		{ key: null, direction: 'asc' }
	]);
	expect(nextSort('size', b)).toEqual({ key: 'size', direction: 'asc' });
});

describe('TableView', () => {
	const rows = Array.from({ length: 120 }, (_, i) => ({ n: 120 - i }));

	it('sorts every row, not just the page shown', () => {
		const view = new TableView(() => rows, { n: (r) => r.n });
		expect(view.shown[0].n).toBe(120);
		view.goTo(3);
		expect(view.shown).toHaveLength(20);
		view.toggle('n');
		expect([view.page, view.shown[0].n, view.shown.length]).toEqual([1, 1, 50]);
	});

	it('falls back to the last page when a filter leaves fewer rows', () => {
		let shown = $state(rows);
		const view = new TableView(() => shown);
		view.goTo(3);
		shown = rows.slice(0, 60);
		expect([view.page, view.pages, view.shown.length]).toEqual([2, 2, 10]);
		shown = [];
		expect([view.page, view.pages, view.total]).toEqual([1, 1, 0]);
	});
});
