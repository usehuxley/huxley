import { beforeEach, describe, expect, it } from 'vitest';
import { tray, type TrayItem } from '@usehuxley/ui';

const tab = (n: number): TrayItem => ({
	key: `ticket:${n}`,
	kind: 'ticket',
	href: `/tickets/${n}`,
	title: `Ticket ${n}`
});
const keys = () => tray.items.map((i) => i.key.split(':')[1]).join(' ');

describe('the work tray', () => {
	beforeEach(() => {
		localStorage.clear();
		tray.clear();
		for (const n of [1, 2, 3, 4]) tray.open(tab(n));
	});

	it('moves tabs to where they are dropped', () => {
		tray.move('ticket:1', 3); // before 4
		expect(keys()).toBe('2 3 1 4');
		tray.move('ticket:4', 0);
		expect(keys()).toBe('4 2 3 1');
		tray.move('ticket:2', 4); // the end
		expect(keys()).toBe('4 3 1 2');
	});

	it('keeps pinned tabs first and open on close all', () => {
		tray.pin('ticket:3');
		expect(keys()).toBe('3 1 2 4');
		tray.pin('ticket:4');
		expect(keys()).toBe('3 4 1 2');
		// Unpinned tabs can't move among the pinned ones, nor pinned after them.
		tray.move('ticket:2', 0);
		expect(keys()).toBe('3 4 2 1');
		tray.move('ticket:3', 4);
		expect(keys()).toBe('4 3 2 1');
		// Refreshing a pinned tab keeps it pinned.
		tray.open({ ...tab(3), title: 'Renamed' });
		expect(tray.items.find((i) => i.key === 'ticket:3')?.pinned).toBe(true);

		tray.closeAll();
		expect(keys()).toBe('4 3');
		tray.pin('ticket:4', false);
		expect(keys()).toBe('3 4');
		// Remembered in this browser.
		expect(JSON.parse(localStorage.getItem('hx-tray') ?? '[]')).toHaveLength(2);
	});

	it('pushes out the oldest unpinned tabs, never pinned ones', () => {
		tray.pin('ticket:1');
		for (let n = 5; n <= 14; n++) tray.open(tab(n));
		expect(tray.items).toHaveLength(12);
		expect(keys()).toBe('1 4 5 6 7 8 9 10 11 12 13 14');
	});
});
