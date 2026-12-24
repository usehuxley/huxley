import type { components } from '@usehuxley/api-client';
import { compact } from '@usehuxley/widgets';

/** A panel's name (sc-263): a live part of a staff page, drawn with the viewer's own work. */
export type PanelName = components['schemas']['DashboardPanel'];

export interface PanelInfo {
	value: PanelName;
	title: string;
	description: string;
	size: { w: number; h: number };
}

/** The panels a dashboard can place, as the designer offers them. */
export const PANELS: PanelInfo[] = [
	{
		value: 'work-summary',
		title: 'Work Summary',
		description:
			'Four numbers: tickets that need you, assigned to you, unassigned in your queues, and approvals waiting on you.',
		size: { w: 12, h: 2 }
	},
	{
		value: 'needs-you',
		title: 'Needs You Now',
		description: 'Your open tickets, the ones that need you first.',
		size: { w: 7, h: 6 }
	},
	{
		value: 'approvals',
		title: 'Waiting on Your Approval',
		description: 'Workflow approvals waiting on you.',
		size: { w: 5, h: 3 }
	},
	{
		value: 'my-runs',
		title: 'Runs You Started',
		description: 'Actions you ran and workflows you started lately.',
		size: { w: 5, h: 4 }
	},
	{
		value: 'get-started',
		title: 'Get Started',
		description: 'Where to go first. Shown to people without the service desk.',
		size: { w: 7, h: 5 }
	},
	{
		value: 'links',
		title: 'Links',
		description: 'The links meant for your teams.',
		size: { w: 5, h: 4 }
	}
];

export const panelInfo = (name: string | null | undefined): PanelInfo | undefined =>
	PANELS.find((p) => p.value === name);

/** What a person can use, for deciding which panels show. */
export interface Viewer {
	grantedPermissions: string[];
	activeModules: string[];
}

const desk = (u: Viewer) =>
	u.activeModules.includes('servicedesk') && u.grantedPermissions.includes('ticket:read');

/** Whether `panel` shows for this person (panels they can't use are left out). */
export function panelShows(panel: string, u: Viewer): boolean {
	const can = (p: string) => u.grantedPermissions.includes(p);
	switch (panel) {
		case 'work-summary':
		case 'needs-you':
			return desk(u);
		case 'get-started':
			return !desk(u);
		case 'my-runs':
			return can('workflow:read');
		case 'links':
			return can('link:read') || can('link:manage');
		case 'approvals':
			return true;
		default:
			return false;
	}
}

/**
 * The cells a person sees: panels they can't use left out, and the rest
 * moved up into the rows that leaves empty (only when something was left out).
 */
export function cellsFor<
	T extends { x: number; y: number; w: number; h: number; panel?: string | null }
>(cells: T[], u: Viewer): T[] {
	const kept = cells.filter((c) => !c.panel || panelShows(c.panel, u));
	return kept.length === cells.length ? cells : compact(kept);
}

/** What the list panels hold, for fitting them (sc-284). */
export interface PanelCounts {
	work?: { mine: unknown[] } | null;
	approvals?: unknown[];
	runs?: unknown[];
	links?: unknown[];
}

/** Rows (of 80px, 16px apart) a list panel needs for `items` entries. */
export function rowsFor(items: number): number {
	// The header, then one 57px line per entry (or the 52px "none" line).
	const px = 51 + (items === 0 ? 52 : items * 57);
	return Math.max(2, Math.ceil((px + 16) / 96));
}

/** How many entries a list panel shows, or null for panels that don't fit. */
function entries(panel: string, data: PanelCounts): number | null {
	switch (panel) {
		case 'needs-you':
			return Math.min(data.work?.mine.length ?? 0, 8);
		case 'approvals':
			return data.approvals?.length ?? 0;
		case 'my-runs':
			return data.runs?.length ?? 0;
		case 'links':
			return data.links?.length ?? 0;
		default:
			return null;
	}
}

/**
 * Auto-height panels (sc-284): a list panel with few entries shrinks to
 * what it holds (never past the height it was given, nor under two rows),
 * and the cells below move up into the space.
 */
export function fitPanels<
	T extends { x: number; y: number; w: number; h: number; panel?: string | null }
>(cells: T[], data: PanelCounts): T[] {
	let changed = false;
	const fitted = cells.map((c) => {
		const n = c.panel ? entries(c.panel, data) : null;
		if (n === null) return c;
		const h = Math.min(c.h, rowsFor(n));
		if (h === c.h) return c;
		changed = true;
		return { ...c, h };
	});
	return changed ? compact(fitted) : cells;
}
