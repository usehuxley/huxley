/**
 * How the access map draws each kind of node (ADR-160): its icon, its
 * colour and its name, for the graph's nodes and its legend. A new kind
 * only needs an entry here; a kind with none is drawn as `FALLBACK`.
 *
 * Colour is never the only cue: every kind has its own icon and its name
 * is written on the node.
 */
import {
	AppWindow,
	Building2,
	CircleHelp,
	Database,
	Laptop,
	Plug,
	Server,
	ShieldCheck,
	UserRound,
	UsersRound
} from '@lucide/svelte';
import type { Component } from 'svelte';

export interface NodeKindStyle {
	label: string;
	icon: Component<{ size?: number; 'aria-hidden'?: boolean | 'true' | 'false' }>;
	/** Its icon on a tint of its colour (whole class names, for Tailwind). */
	tone: string;
	/** The accent bar on the node's left edge. */
	bar: string;
}

// Whole class names, so Tailwind finds them. The categorical hues are at
// least 3:1 on the surface in both themes (packages/ui theme.css).
const HUES = {
	blue: ['bg-cat-blue/12 text-cat-blue', 'bg-cat-blue'],
	indigo: ['bg-cat-indigo/12 text-cat-indigo', 'bg-cat-indigo'],
	violet: ['bg-cat-violet/12 text-cat-violet', 'bg-cat-violet'],
	pink: ['bg-cat-pink/12 text-cat-pink', 'bg-cat-pink'],
	orange: ['bg-cat-orange/12 text-cat-orange', 'bg-cat-orange'],
	amber: ['bg-cat-amber/12 text-cat-amber', 'bg-cat-amber'],
	green: ['bg-cat-green/12 text-cat-green', 'bg-cat-green'],
	teal: ['bg-cat-teal/12 text-cat-teal', 'bg-cat-teal'],
	slate: ['bg-cat-slate/12 text-cat-slate', 'bg-cat-slate']
} as const;

function style(label: string, icon: NodeKindStyle['icon'], hue: keyof typeof HUES): NodeKindStyle {
	const [tone, bar] = HUES[hue];
	return { label, icon, tone, bar };
}

/** Each node kind's look, in the order the legend lists them. */
export const NODE_KIND_STYLES: Record<string, NodeKindStyle> = {
	identity: style('Identity', UserRound, 'blue'),
	role: style('Role', ShieldCheck, 'pink'),
	group: style('Group', UsersRound, 'orange'),
	app: style('App', AppWindow, 'violet'),
	connection: style('Connection', Plug, 'amber'),
	tenant: style('Tenant', Building2, 'indigo'),
	system: style('System', Server, 'slate'),
	agent: style('Agent', Laptop, 'teal'),
	data_store: style('Data Store', Database, 'green')
};

/** A kind with no entry above. */
export const FALLBACK: NodeKindStyle = style('Other', CircleHelp, 'slate');

export function nodeKindStyle(kind: string | null | undefined): NodeKindStyle {
	return (kind && NODE_KIND_STYLES[kind]) || FALLBACK;
}

/**
 * The kinds a graph shows, for its legend: in the order above, then
 * "Other" once if any kind has no entry.
 */
export function legendKinds(kinds: Iterable<string>): { kind: string; style: NodeKindStyle }[] {
	const present = new Set(kinds);
	const known = Object.keys(NODE_KIND_STYLES).filter((k) => present.has(k));
	const other = [...present].some((k) => !(k in NODE_KIND_STYLES));
	return [
		...known.map((kind) => ({ kind, style: NODE_KIND_STYLES[kind] })),
		...(other ? [{ kind: 'other', style: FALLBACK }] : [])
	];
}
