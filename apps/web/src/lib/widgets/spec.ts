import type { components } from '@usehuxley/api-client';
import { toYaml } from '#lib/workflows/yaml.ts';

/** A widget's spec (ADR-134): its question and how it's shown. */
export type WidgetSpec = components['schemas']['WidgetSpec'];
export type WidgetVisual = components['schemas']['WidgetVisual'];
export type WidgetChart = components['schemas']['WidgetChart'];
export type WidgetResult = components['schemas']['WidgetResult'];
export type QuerySpec = components['schemas']['QuerySpec'];
export type Source = components['schemas']['AnalyticsSource'];

/** The charts a widget can be, with labels and what each needs. */
export const CHARTS: { value: WidgetChart; label: string; hint: string }[] = [
	{ value: 'number', label: 'Number', hint: 'One measure, not grouped.' },
	{ value: 'bar', label: 'Bars', hint: 'One or two groupings.' },
	{ value: 'line', label: 'Line', hint: 'One or two groupings, often by time.' },
	{ value: 'area', label: 'Area', hint: 'One or two groupings; a second stacks.' },
	{ value: 'pie', label: 'Donut', hint: 'One measure by one grouping.' },
	{ value: 'table', label: 'Table', hint: 'Any shape.' },
	{ value: 'code', label: 'Code', hint: 'Your own SVG, drawn by a template.' }
];

/** The size a chart takes by default: grid columns (of 12) and rows. */
export function defaultSize(chart: WidgetChart): { w: number; h: number } {
	return chart === 'number' ? { w: 3, h: 2 } : { w: 6, h: 4 };
}

/** A code visual to start from: bars from the first grouping and measure. */
export const STARTER_TEMPLATE = `{# rows, columns, maxima, colors, title, width and height are yours to draw with #}
{% set label = columns[0].key %}
{% set value = columns[columns | length - 1].key %}
{% set top = maxima[value] or 1 %}
{% set band = width / ((rows | length) or 1) %}
<svg viewBox="0 0 {{ width }} {{ height }}">
  {% for r in rows %}
    {% set h = (r[value] or 0) / top * (height - 30) %}
    <rect x="{{ loop.index0 * band + 4 }}" y="{{ height - 20 - h }}" width="{{ band - 8 }}" height="{{ h }}" rx="3" fill="{{ colors[0] }}"/>
    <text x="{{ loop.index0 * band + band / 2 }}" y="{{ height - 6 }}" font-size="11" text-anchor="middle" fill="#6b7280">{{ r[label] }}</text>
  {% endfor %}
</svg>`;

/** A new widget: open tickets as a number. */
export function newSpec(source = 'tickets'): WidgetSpec {
	return {
		query: { source, measures: [{ fn: 'count' }], dimensions: [], filters: [], sort: [] },
		visual: { type: 'number' }
	};
}

/** The spec without empty parts (what the API keeps). */
export function cleanSpec(spec: WidgetSpec): WidgetSpec {
	const v = spec.visual;
	const visual: WidgetVisual = { type: v.type };
	if (v.colors?.length) visual.colors = v.colors;
	if (v.format && (v.format.style !== 'number' || v.format.places != null || v.format.currency)) {
		visual.format = {
			style: v.format.style ?? 'number',
			...(v.format.places != null ? { places: v.format.places } : {}),
			...(v.format.style === 'money' && v.format.currency ? { currency: v.format.currency } : {})
		};
	}
	if (v.thresholds?.length) visual.thresholds = v.thresholds;
	if (v.type === 'code') visual.template = v.template ?? '';
	const q = spec.query;
	const query: QuerySpec = {
		source: q.source,
		measures: q.measures ?? [],
		dimensions: q.dimensions ?? [],
		filters: q.filters ?? [],
		sort: q.sort ?? []
	};
	if (q.limit) query.limit = q.limit;
	const out: WidgetSpec = { query, visual };
	if (spec.fixedRange) out.fixedRange = true;
	if (spec.size) out.size = spec.size;
	if (spec.portal) out.portal = true;
	return out;
}

/** The widget as its file in packs and Git sync (ADR-130 envelope). */
export function widgetYaml(
	item: { key: string; name: string; description?: string | null },
	spec: WidgetSpec
): string {
	return toYaml({
		apiVersion: 'usehuxley.io/v1',
		kind: 'Widget',
		metadata: {
			key: item.key,
			name: item.name,
			...(item.description ? { description: item.description } : {})
		},
		spec: cleanSpec(spec)
	});
}

/** A widget document's spec, or what's wrong with it. */
export function specFromDocument(document: unknown): { spec: WidgetSpec } | { error: string } {
	if (!document || typeof document !== 'object') return { error: 'Write a Widget document.' };
	const d = document as { kind?: unknown; spec?: unknown };
	if (d.kind !== 'Widget') return { error: 'kind must be Widget.' };
	const spec = d.spec as WidgetSpec | undefined;
	if (!spec || typeof spec !== 'object' || !spec.query || !spec.visual) {
		return { error: 'spec needs a query and a visual.' };
	}
	return { spec };
}
