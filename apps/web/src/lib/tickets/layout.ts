// How someone lays out the ticket page (sc-184): the order of the side
// panel's sections and of the main column's cards, which are hidden, and
// which side panel sections are collapsed. Kept per person on the server
// (the `ticket.layout` UI preference), so it follows them to every ticket
// and every browser.

/** The preference key the layout is kept under. */
export const LAYOUT_KEY = 'ticket.layout';

export interface SectionInfo {
	id: string;
	/** Title Case, for the Customize Layout dialog. */
	label: string;
	/** When it's only on some tickets: which. */
	hint?: string;
	/** Always shown: can't be hidden or moved (others move past it). */
	locked?: boolean;
}

/** The side panel's sections, in their default order. */
export const SIDEBAR_SECTIONS: readonly SectionInfo[] = [
	{ id: 'status', label: 'Status' },
	{ id: 'properties', label: 'Properties' },
	{
		id: 'recommendations',
		label: 'Who Should Take It',
		hint: 'Open tickets with suggestions or skill requirements, when you can change them'
	},
	{ id: 'sla', label: 'SLA', hint: 'Tickets under an SLA' },
	{ id: 'project', label: 'Project', hint: 'With the Projects module' },
	{ id: 'details', label: 'Details' },
	{ id: 'time', label: 'Time' },
	{ id: 'appointments', label: 'Appointments' },
	{ id: 'links', label: 'Linked Tickets' }
];

/**
 * The main column's cards, in their default order. The description always
 * comes first and isn't listed; the conversation (the thread and the reply
 * box) is always shown, and the others can go above or below it.
 */
export const CENTER_SECTIONS: readonly SectionInfo[] = [
	{ id: 'problem', label: 'Problem', hint: 'Problem tickets' },
	{ id: 'change', label: 'Change', hint: 'Change tickets' },
	{ id: 'insight', label: 'Insight' },
	{ id: 'conversation', label: 'Conversation', locked: true },
	{ id: 'actions', label: 'Actions' },
	{ id: 'assets', label: 'Assets', hint: 'With the Assets module' },
	{ id: 'parts', label: 'Parts', hint: 'With the Inventory module' },
	{ id: 'expenses', label: 'Expenses', hint: 'With the Expenses module' },
	{ id: 'csat', label: 'Satisfaction', hint: 'Tickets with a survey' },
	{ id: 'sentiment', label: 'Sentiment', hint: 'Tickets with sentiment readings' },
	{ id: 'knowledge', label: 'Knowledge', hint: 'With the Knowledge module' }
];

export interface TicketLayout {
	sidebar: string[];
	center: string[];
	/** Hidden sections of either list. */
	hidden: string[];
	/** Collapsed side panel sections. */
	collapsed: string[];
}

export function defaultLayout(): TicketLayout {
	return {
		sidebar: SIDEBAR_SECTIONS.map((s) => s.id),
		center: CENTER_SECTIONS.map((s) => s.id),
		hidden: [],
		collapsed: []
	};
}

const strings = (v: unknown): string[] =>
	Array.isArray(v) ? v.filter((s): s is string => typeof s === 'string') : [];

/**
 * A saved order made whole: known ids in the saved order (once each, stale
 * ones dropped), and sections it doesn't know (added since it was saved)
 * placed where they'd be by default: after the section that comes before
 * them by default.
 */
export function mergeOrder(saved: readonly string[], defaults: readonly string[]): string[] {
	const known = new Set(defaults);
	const order: string[] = [];
	for (const id of saved) if (known.has(id) && !order.includes(id)) order.push(id);
	defaults.forEach((id, i) => {
		if (order.includes(id)) return;
		const before = defaults
			.slice(0, i)
			.reverse()
			.find((d) => order.includes(d));
		order.splice(before === undefined ? 0 : order.indexOf(before) + 1, 0, id);
	});
	return order;
}

/** A stored layout (anything, or nothing) as a whole, valid one. */
export function normalize(stored: unknown): TicketLayout {
	const s = (typeof stored === 'object' && stored !== null ? stored : {}) as Record<
		string,
		unknown
	>;
	const sidebarIds = SIDEBAR_SECTIONS.map((x) => x.id);
	const centerIds = CENTER_SECTIONS.map((x) => x.id);
	const hideable = new Set(
		[...SIDEBAR_SECTIONS, ...CENTER_SECTIONS].filter((x) => !x.locked).map((x) => x.id)
	);
	return {
		sidebar: mergeOrder(strings(s.sidebar), sidebarIds),
		center: mergeOrder(strings(s.center), centerIds),
		hidden: [...new Set(strings(s.hidden).filter((id) => hideable.has(id)))],
		collapsed: [...new Set(strings(s.collapsed).filter((id) => sidebarIds.includes(id)))]
	};
}

/** `order` with `a` and `b` swapped. */
export function swap(order: readonly string[], a: string, b: string): string[] {
	const i = order.indexOf(a);
	const j = order.indexOf(b);
	if (i < 0 || j < 0) return [...order];
	const next = [...order];
	[next[i], next[j]] = [next[j], next[i]];
	return next;
}

/** `order` with `id` moved to just before `before` (to the end when null). */
export function moveBefore(order: readonly string[], id: string, before: string | null): string[] {
	if (id === before || !order.includes(id)) return [...order];
	const next = order.filter((x) => x !== id);
	const at = before === null ? -1 : next.indexOf(before);
	next.splice(at < 0 ? next.length : at, 0, id);
	return next;
}

/** `list` with `id` in it or not. */
export function toggled(list: readonly string[], id: string, on: boolean): string[] {
	const without = list.filter((x) => x !== id);
	return on ? [...without, id] : without;
}
