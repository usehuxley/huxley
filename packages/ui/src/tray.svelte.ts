// The work tray: what someone has open (tickets, clients, runs, ...) as tabs
// across the top of the app, so switching between them never loses the place.
// Kept per browser in localStorage; pages add themselves with `tray.open()`.
// Tabs can be reordered and pinned: pinned tabs come first, survive "close
// all", and are never pushed out when too many are open.

export type TrayKind = 'ticket' | 'client' | 'run' | 'workflow' | 'project' | 'other';

export type TrayItem = {
	/** Stable identity, e.g. `ticket:4812`. */
	key: string;
	kind: TrayKind;
	href: string;
	title: string;
	/** Second line, e.g. the client. */
	subtitle?: string;
	/** A countdown to show as a ring, e.g. a ticket's resolution SLA. */
	clock?: { from: string; due: string; paused?: boolean } | null;
	/** For runs: whether it is still going. */
	state?: 'running' | 'done' | 'failed' | null;
	/** Shown as a coloured initial for clients. */
	color?: string | null;
	/** Kept open by "close all", and listed first. */
	pinned?: boolean;
	/** Has edits that aren't saved yet: marked, and closing it asks first. */
	unsaved?: boolean;
};

import { untrack } from 'svelte';

const STORAGE_KEY = 'hx-tray';
const MAX_ITEMS = 12;

function load(): TrayItem[] {
	try {
		const raw = localStorage.getItem(STORAGE_KEY);
		const parsed: unknown = raw ? JSON.parse(raw) : [];
		return Array.isArray(parsed)
			? parsed.filter(
					(i): i is TrayItem => typeof i?.key === 'string' && typeof i?.href === 'string'
				)
			: [];
	} catch {
		return [];
	}
}

/** Pinned items first, otherwise in the order given. */
function pinnedFirst(items: TrayItem[]): TrayItem[] {
	return [...items.filter((i) => i.pinned), ...items.filter((i) => !i.pinned)];
}

/** At most MAX_ITEMS, dropping the oldest unpinned ones (pinned ones stay). */
function bounded(items: TrayItem[]): TrayItem[] {
	let extra = items.length - MAX_ITEMS;
	if (extra <= 0) return items;
	return items.filter((i) => i.pinned || extra-- <= 0);
}

class Tray {
	items = $state<TrayItem[]>([]);
	#loaded = false;

	/** Reads the saved tray. Call once in the browser (the shell does). */
	restore() {
		if (this.#loaded) return;
		this.#loaded = true;
		this.items = pinnedFirst(load());
	}

	#save() {
		try {
			localStorage.setItem(STORAGE_KEY, JSON.stringify(this.items));
		} catch {
			/* not persisted */
		}
	}

	/** Adds an item, or refreshes it in place if it is already open. */
	open(item: TrayItem) {
		// Pages call this from an effect: don't let the effect depend on the tray.
		untrack(() => this.#open(item));
	}

	#open(item: TrayItem) {
		this.restore();
		const at = this.items.findIndex((i) => i.key === item.key);
		if (at >= 0) {
			// A page refreshing its tab doesn't unpin it.
			this.items[at] = { ...this.items[at], ...item, pinned: this.items[at].pinned };
		} else {
			this.items = bounded([...this.items, { ...item, pinned: false }]);
		}
		this.#save();
	}

	/** Updates an open item without opening it. */
	update(key: string, patch: Partial<TrayItem>) {
		untrack(() => this.#update(key, patch));
	}

	#update(key: string, patch: Partial<TrayItem>) {
		const at = this.items.findIndex((i) => i.key === key);
		if (at < 0) return;
		this.items[at] = { ...this.items[at], ...patch };
		this.#save();
	}

	close(key: string) {
		this.items = this.items.filter((i) => i.key !== key);
		this.#save();
	}

	/** Closes every tab except the pinned ones. */
	closeAll() {
		this.items = this.items.filter((i) => i.pinned);
		this.#save();
	}

	/** Closes every tab, pinned or not. */
	clear() {
		this.items = [];
		this.#save();
	}

	/** Pins or unpins a tab. Pinned tabs move to the end of the pinned ones; unpinned, to the start of the rest. */
	pin(key: string, pinned = true) {
		const item = this.items.find((i) => i.key === key);
		if (!item || !!item.pinned === pinned) return;
		const rest = this.items.filter((i) => i.key !== key);
		const pinnedCount = rest.filter((i) => i.pinned).length;
		rest.splice(pinnedCount, 0, { ...item, pinned });
		this.items = rest;
		this.#save();
	}

	/**
	 * Moves a tab to `index` (in the list as it is now). It stays among its
	 * own kind: a pinned tab among the pinned ones, any other after them.
	 */
	move(key: string, index: number) {
		const from = this.items.findIndex((i) => i.key === key);
		if (from < 0) return;
		const item = this.items[from];
		const rest = this.items.filter((i) => i.key !== key);
		const pinnedCount = rest.filter((i) => i.pinned).length;
		let to = index > from ? index - 1 : index;
		to = item.pinned
			? Math.min(Math.max(to, 0), pinnedCount)
			: Math.min(Math.max(to, pinnedCount), rest.length);
		if (to === from) return;
		rest.splice(to, 0, item);
		this.items = rest;
		this.#save();
	}
}

/** The one tray for this browser tab. */
export const tray = new Tray();

/** How much of a clock has run, 0 to 1 (over 1 when overdue). */
export function clockUsed(clock: { from: string; due: string }, now: number): number {
	const from = new Date(clock.from).getTime();
	const due = new Date(clock.due).getTime();
	if (!(due > from)) return now >= due ? 1 : 0;
	return Math.max(0, (now - from) / (due - from));
}

/** The tone of a clock: on track, past half, or in its last quarter or breached. */
export function clockTone(used: number): 'ok' | 'warn' | 'danger' {
	return used >= 0.75 ? 'danger' : used >= 0.5 ? 'warn' : 'ok';
}
