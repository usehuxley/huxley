/**
 * The kinds of item an engine project holds, in the order its page shows
 * them, with what the page needs to list, add and make each.
 */

export type ProjectKind =
	| 'workflow'
	| 'form'
	| 'script'
	| 'snippet'
	| 'dataset'
	| 'report'
	| 'report_block'
	| 'widget'
	| 'dashboard';
export type ProjectPlural =
	| 'workflows'
	| 'forms'
	| 'scripts'
	| 'snippets'
	| 'datasets'
	| 'reports'
	| 'reportBlocks'
	| 'widgets'
	| 'dashboards';

export interface KindInfo {
	kind: ProjectKind;
	/** As the project's items and counts name them. */
	plural: ProjectPlural;
	/** e.g. "Workflows", a group's heading. */
	title: string;
	/** e.g. "workflow". */
	one: string;
	/** e.g. "report blocks" (default: `plural`). */
	many?: string;
	/** The permission to change items of the kind (and so add or take them out). */
	write: string;
}

export const KINDS: readonly KindInfo[] = [
	{
		kind: 'workflow',
		plural: 'workflows',
		title: 'Workflows',
		one: 'workflow',
		write: 'workflow:write'
	},
	{ kind: 'form', plural: 'forms', title: 'Forms', one: 'form', write: 'form:manage' },
	{ kind: 'script', plural: 'scripts', title: 'Scripts', one: 'script', write: 'script:manage' },
	{
		kind: 'snippet',
		plural: 'snippets',
		title: 'Snippets',
		one: 'snippet',
		write: 'snippet:manage'
	},
	{
		kind: 'dataset',
		plural: 'datasets',
		title: 'Datasets',
		one: 'dataset',
		write: 'dataset:manage'
	},
	{ kind: 'report', plural: 'reports', title: 'Reports', one: 'report', write: 'report:manage' },
	{
		kind: 'report_block',
		plural: 'reportBlocks',
		title: 'Report Blocks',
		one: 'report block',
		many: 'report blocks',
		write: 'report:manage'
	},
	{ kind: 'widget', plural: 'widgets', title: 'Widgets', one: 'widget', write: 'dashboard:manage' },
	{
		kind: 'dashboard',
		plural: 'dashboards',
		title: 'Dashboards',
		one: 'dashboard',
		write: 'dashboard:manage'
	}
];

export const kindInfo = (kind: string): KindInfo | undefined => KINDS.find((k) => k.kind === kind);

/** "2 workflows · 1 form", or "No items yet". */
export function countsLine(counts: Partial<Record<ProjectPlural, number>>): string {
	const parts = KINDS.filter((k) => (counts[k.plural] ?? 0) > 0).map((k) => {
		const n = counts[k.plural] ?? 0;
		return `${n} ${n === 1 ? k.one : (k.many ?? k.plural)}`;
	});
	return parts.length ? parts.join(' · ') : 'No items yet';
}
