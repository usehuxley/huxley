/**
 * The report designer's blocks (ADR-133): their types as the API has them,
 * what the designer shows for each (icon, colour, name, what it's for), new
 * ones, and walking the tree (sections, columns, headers and footers hold
 * blocks of their own).
 */
import {
	BarChart3,
	Columns2,
	FileCode2,
	Heading1,
	Image,
	LayoutPanelTop,
	ListOrdered,
	Minus,
	MoveVertical,
	PanelBottom,
	PanelTop,
	Puzzle,
	Scissors,
	SquareDashed,
	Table2,
	TextAlignStart
} from '@lucide/svelte';
import type { components } from '@usehuxley/api-client';
import type { Component } from 'svelte';

export type Block = components['schemas']['ReportBlockNode'];
export type BlockType = Block['type'];
export type TextStyle = components['schemas']['ReportTextStyle'];
/** What the designer's canvas shows. */
export type Mode = 'design' | 'code' | 'preview';
export type ReportSpec = components['schemas']['ReportSpec'];

const OPTIONAL = new Set([
	'if',
	'repeat',
	'as',
	'empty',
	'stripe',
	'background',
	'border',
	'title',
	'format',
	'color',
	'align',
	'font'
]);

/**
 * A spec ready to send: fields left empty in the designer (an empty
 * "Show only if", a style with nothing set) are dropped.
 */
export function cleanSpec<T>(value: T): T {
	return clean(value) as T;
}

function clean(value: unknown): unknown {
	if (Array.isArray(value)) return value.map((v: unknown) => clean(v));
	if (value && typeof value === 'object') {
		const out: Record<string, unknown> = {};
		for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
			if (v === null || v === undefined) continue;
			if (v === '' && OPTIONAL.has(k)) continue;
			const cleaned = clean(v);
			if (k === 'style' && cleaned && typeof cleaned === 'object' && !Object.keys(cleaned).length)
				continue;
			out[k] = cleaned;
		}
		return out;
	}
	return value;
}

export interface BlockInfo {
	type: BlockType;
	label: string;
	/** What it's for, in the picker. */
	blurb: string;
	icon: Component<{ size?: number }>;
	/** Its icon's colour on a tint of it (whole class names, for Tailwind). */
	tone: string;
	/** Only at the top of a report. */
	topOnly?: boolean;
}

const TONE = {
	blue: 'bg-cat-blue/12 text-cat-blue',
	indigo: 'bg-cat-indigo/12 text-cat-indigo',
	violet: 'bg-cat-violet/12 text-cat-violet',
	pink: 'bg-cat-pink/12 text-cat-pink',
	orange: 'bg-cat-orange/12 text-cat-orange',
	amber: 'bg-cat-amber/12 text-cat-amber',
	green: 'bg-cat-green/12 text-cat-green',
	teal: 'bg-cat-teal/12 text-cat-teal',
	slate: 'bg-surface-sunken text-fg-muted'
} as const;

export const BLOCKS: readonly BlockInfo[] = [
	{
		type: 'heading',
		label: 'Heading',
		blurb: 'A title for the page or a part of it.',
		icon: Heading1,
		tone: TONE.indigo
	},
	{
		type: 'text',
		label: 'Text',
		blurb: 'A paragraph, with values and **bold**.',
		icon: TextAlignStart,
		tone: TONE.blue
	},
	{
		type: 'table',
		label: 'Table',
		blurb: 'A row for each line, record or query row.',
		icon: Table2,
		tone: TONE.green
	},
	{
		type: 'chart',
		label: 'Chart',
		blurb: 'Bars, a line or a pie from a query.',
		icon: BarChart3,
		tone: TONE.orange
	},
	{
		type: 'image',
		label: 'Image',
		blurb: 'A logo or picture (PNG or JPEG).',
		icon: Image,
		tone: TONE.pink
	},
	{
		type: 'columns',
		label: 'Columns',
		blurb: 'Blocks side by side, e.g. two addresses.',
		icon: Columns2,
		tone: TONE.teal
	},
	{
		type: 'section',
		label: 'Section',
		blurb: 'A group of blocks: in a box, shown only if, or repeated.',
		icon: SquareDashed,
		tone: TONE.violet
	},
	{
		type: 'block',
		label: 'Report Block',
		blurb: 'A reusable block, such as your company header.',
		icon: Puzzle,
		tone: TONE.amber
	},
	{
		type: 'page_number',
		label: 'Page Number',
		blurb: '“Page 2 of 5”.',
		icon: ListOrdered,
		tone: TONE.slate
	},
	{
		type: 'divider',
		label: 'Divider',
		blurb: 'A line across the page.',
		icon: Minus,
		tone: TONE.slate
	},
	{
		type: 'spacer',
		label: 'Space',
		blurb: 'Room between blocks.',
		icon: MoveVertical,
		tone: TONE.slate
	},
	{
		type: 'page_break',
		label: 'Page Break',
		blurb: 'Start a new page.',
		icon: Scissors,
		tone: TONE.slate
	},
	{
		type: 'header',
		label: 'Page Header',
		blurb: 'Blocks at the top of every page.',
		icon: PanelTop,
		tone: TONE.slate,
		topOnly: true
	},
	{
		type: 'footer',
		label: 'Page Footer',
		blurb: 'Blocks at the bottom of every page.',
		icon: PanelBottom,
		tone: TONE.slate,
		topOnly: true
	},
	{
		type: 'markup',
		label: 'Markup',
		blurb: 'Report markup, written by hand.',
		icon: FileCode2,
		tone: TONE.slate
	}
];

export const blockInfo = (type: BlockType): BlockInfo =>
	BLOCKS.find((b) => b.type === type) ?? {
		type,
		label: type,
		blurb: '',
		icon: LayoutPanelTop,
		tone: TONE.slate
	};

/** A new block of `type`, with something in it to start from. */
export function newBlock(type: BlockType): Block {
	switch (type) {
		case 'heading':
			return { type, text: 'Heading' };
		case 'text':
			return { type, text: 'Some text.' };
		case 'table':
			return {
				type,
				source: 'record.lines',
				columns: [
					{ label: 'Item', value: '{{ row.description }}', width: 3 },
					{ label: 'Amount', value: '{{ row.amount }}', align: 'right' }
				]
			};
		case 'chart':
			return {
				type,
				chart: 'bar',
				source: 'data.rows',
				label: '{{ row.label }}',
				value: '{{ row.count }}'
			};
		case 'image':
			return { type, src: '{{ brand.logo }}', height: 32, optional: true };
		case 'columns':
			return { type, columns: [{ blocks: [] }, { blocks: [] }] };
		case 'section':
			return { type, blocks: [] };
		case 'block':
			return { type, key: '' };
		case 'page_number':
			return { type, style: { align: 'right', size: 8 } };
		case 'divider':
			return { type };
		case 'spacer':
			return { type, height: 12 };
		case 'page_break':
			return { type };
		case 'header':
			return { type, blocks: [] };
		case 'footer':
			return { type, blocks: [] };
		case 'markup':
			return { type, content: '<p>Markup</p>' };
	}
}

/** The lists of blocks inside a block, with a name for each. */
export function childLists(block: Block): { label: string; blocks: Block[] }[] {
	switch (block.type) {
		case 'section':
		case 'header':
		case 'footer':
			return [{ label: '', blocks: block.blocks ?? (block.blocks = []) }];
		case 'columns':
			return block.columns.map((c, i) => ({
				label: `Column ${i + 1}`,
				blocks: c.blocks ?? (c.blocks = [])
			}));
		default:
			return [];
	}
}

/** One line saying what a block shows, for its card on the canvas. */
export function summary(block: Block): string {
	switch (block.type) {
		case 'heading':
		case 'text':
			return block.text;
		case 'table':
			return `${block.columns.length} column${block.columns.length === 1 ? '' : 's'} · a row for each of ${block.source}`;
		case 'chart':
			return `${block.chart ?? 'bar'} chart of ${block.source}${block.title ? `: ${block.title}` : ''}`;
		case 'image':
			return block.src.startsWith('data:') ? 'An image' : block.src;
		case 'columns':
			return `${block.columns.length} columns`;
		case 'section': {
			const parts = [];
			if (block.if) parts.push(`if ${block.if}`);
			if (block.repeat) parts.push(`for each ${block.as ?? 'item'} in ${block.repeat}`);
			return parts.join(' · ') || 'A group of blocks';
		}
		case 'block':
			return block.key ? `Includes ${block.key}` : 'Choose a report block';
		case 'page_number':
			return block.format ?? 'Page {page} of {pages}';
		case 'spacer':
			return `${block.height ?? 12} pt`;
		case 'markup':
			return block.content.split('\n')[0] ?? '';
		case 'header':
			return 'At the top of every page';
		case 'footer':
			return 'At the bottom of every page';
		default:
			return '';
	}
}

/** A deep copy (for Duplicate). */
export const copyBlock = (block: Block): Block => JSON.parse(JSON.stringify(block)) as Block;

/** Moves item `from` of `list` to gap `gap` (0: the start); its new index. */
export function moveIn<T>(list: T[], from: number, gap: number): number {
	const [item] = list.splice(from, 1);
	const at = gap > from ? gap - 1 : gap;
	list.splice(at, 0, item);
	return at;
}

/** The record kinds a report can be the PDF of. */
export const RECORDS = [
	{ value: 'invoice', label: 'Invoice', lists: ['record.lines'] },
	{ value: 'quote', label: 'Quote', lists: ['record.sections', 'record.options', 'record.lines'] },
	{ value: 'purchase_order', label: 'Purchase order', lists: ['record.lines'] },
	{
		value: 'business_review',
		label: 'Business review',
		lists: ['record.sections', 'record.actionItems']
	},
	{ value: 'ticket', label: 'Ticket', lists: ['record.comments'] },
	{
		value: 'agreement',
		label: 'Agreement',
		lists: ['record.facts', 'record.lines', 'record.rates']
	},
	{ value: 'policy', label: 'Policy', lists: ['record.facts', 'record.paragraphs'] }
] as const;

export const RECORD_OPTIONS = [
	{ value: '', label: 'None: a data report' },
	...RECORDS.map((r) => ({ value: r.value, label: r.label }))
];

export const recordLabel = (record: string | null | undefined): string =>
	RECORDS.find((r) => r.value === record)?.label ?? 'Data report';

/** What a table's or chart's rows can come from, for the spec. */
export function sourcesFor(spec: ReportSpec): string[] {
	const record = RECORDS.find((r) => r.value === spec.record);
	return [...Object.keys(spec.data ?? {}).map((k) => `data.${k}`), ...(record?.lists ?? [])];
}
