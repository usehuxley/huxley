import { describe, expect, it } from 'vitest';
import { cellsFor, fitPanels, panelShows, rowsFor } from './panels.ts';

const cell = (id: string, x: number, y: number, w: number, h: number, panel?: string) => ({
	id,
	x,
	y,
	w,
	h,
	panel
});

// The built-in Home dashboard's layout (huxley_analytics::dashboards::home).
const HOME = [
	cell('summary', 0, 0, 12, 2, 'work-summary'),
	cell('needs-you', 0, 2, 7, 6, 'needs-you'),
	cell('get-started', 0, 8, 7, 5, 'get-started'),
	cell('runs', 7, 2, 5, 4, 'my-runs'),
	cell('approvals', 7, 6, 5, 3, 'approvals')
];

describe('panels', () => {
	it('shows the service desk panels only with the service desk', () => {
		const tech = {
			grantedPermissions: ['ticket:read', 'workflow:read'],
			activeModules: ['servicedesk']
		};
		expect(panelShows('needs-you', tech)).toBe(true);
		expect(panelShows('get-started', tech)).toBe(false);
		expect(cellsFor(HOME, tech).map((c) => c.id)).toEqual([
			'summary',
			'needs-you',
			'runs',
			'approvals'
		]);
	});

	it('moves the rest up when panels are left out', () => {
		const builder = { grantedPermissions: ['workflow:read'], activeModules: [] };
		const shown = cellsFor(HOME, builder);
		expect(shown.map((c) => [c.id, c.x, c.y])).toEqual([
			['get-started', 0, 0],
			['runs', 7, 0],
			['approvals', 7, 4]
		]);
	});

	it('leaves the layout alone when nothing is left out', () => {
		const all = {
			grantedPermissions: ['ticket:read', 'workflow:read'],
			activeModules: ['servicedesk']
		};
		const layout = [cell('a', 0, 3, 6, 2), cell('b', 6, 0, 6, 2, 'approvals')];
		expect(cellsFor(layout, all)).toBe(layout);
	});
});

describe('fitPanels', () => {
	it('shrinks list panels to what they hold, and moves the rest up', () => {
		const layout = [
			cell('needs-you', 0, 0, 7, 6, 'needs-you'),
			cell('runs', 7, 0, 5, 4, 'my-runs'),
			cell('approvals', 7, 4, 5, 3, 'approvals'),
			cell('below', 0, 6, 12, 2)
		];
		const fitted = fitPanels(layout, {
			work: { mine: [1, 2] },
			runs: [],
			approvals: [1]
		});
		expect(fitted.map((c) => [c.id, c.y, c.h])).toEqual([
			['needs-you', 0, 2],
			['runs', 0, 2],
			['approvals', 2, 2],
			['below', 4, 2]
		]);
	});

	it('never grows a panel, and leaves a full one alone', () => {
		const layout = [cell('needs-you', 0, 0, 7, 3, 'needs-you')];
		const full = { work: { mine: Array.from({ length: 20 }, (_, i) => i) } };
		expect(fitPanels(layout, full)).toBe(layout);
		expect(rowsFor(8)).toBe(6);
	});
});
