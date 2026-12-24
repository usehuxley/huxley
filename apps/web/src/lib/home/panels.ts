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
