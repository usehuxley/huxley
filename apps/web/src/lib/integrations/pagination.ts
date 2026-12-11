/**
 * An action's pagination as the integration page edits it (ADR-128): the
 * styles, which fields each uses, and reading the Edit form back into the
 * overlay's `pagination`.
 */
import type { components } from '@usehuxley/api-client';

export type Pagination = components['schemas']['Pagination'];
export type PageStyle = components['schemas']['PageStyle'];

export interface StyleSpec {
	value: PageStyle;
	label: string;
	hint: string;
	/** Fields this style uses, besides the ones every style has. */
	fields: PaginationField[];
}

export type PaginationField =
	| 'next'
	| 'cursor'
	| 'param'
	| 'body_field'
	| 'page_size'
	| 'limit_param'
	| 'size_param'
	| 'start'
	| 'total'
	| 'total_pages'
	| 'page_info';

export const STYLES: StyleSpec[] = [
	{
		value: 'next_url',
		label: 'Next page URL in the response',
		hint: 'e.g. @odata.nextLink or links.next',
		fields: ['next']
	},
	{
		value: 'link_header',
		label: 'Link header',
		hint: 'Link: <…>; rel="next", as GitHub and ConnectWise PSA send',
		fields: []
	},
	{
		value: 'cursor',
		label: 'Cursor',
		hint: 'The response gives a cursor; send it back as a parameter or in the body',
		fields: ['cursor', 'param', 'body_field']
	},
	{
		value: 'page',
		label: 'Page number',
		hint: 'page=1, page=2, …; stops at an empty page or the total',
		fields: ['param', 'start', 'page_size', 'size_param', 'total_pages']
	},
	{
		value: 'offset',
		label: 'Offset',
		hint: 'Skip counts, e.g. offset and limit, skip and take, $skip and $top',
		fields: ['param', 'page_size', 'limit_param', 'total']
	},
	{
		value: 'relay',
		label: 'GraphQL pageInfo',
		hint: 'pageInfo { endCursor hasNextPage }',
		fields: ['page_info', 'param', 'body_field']
	}
];

export const FIELD_LABELS: Record<PaginationField, { label: string; hint: string }> = {
	next: { label: 'Next page URL', hint: 'Path in the response, e.g. @odata.nextLink' },
	cursor: { label: 'Cursor', hint: 'Path in the response, e.g. meta.next_cursor' },
	param: { label: 'Query parameter', hint: 'e.g. cursor, page or offset' },
	body_field: {
		label: 'Or body field',
		hint: 'Send the cursor in the JSON body instead, e.g. variables.after'
	},
	page_size: { label: 'Page size', hint: '1 to 1000 items' },
	limit_param: { label: 'Page size parameter', hint: 'e.g. limit, take or $top' },
	size_param: { label: 'Page size parameter', hint: 'e.g. pageSize or per_page' },
	start: { label: 'First page', hint: 'Default 1' },
	total: { label: 'Total items', hint: 'Path in the response, e.g. count' },
	total_pages: { label: 'Total pages', hint: 'Path in the response, e.g. meta.total_pages' },
	page_info: { label: 'pageInfo', hint: 'Path in the response, e.g. data.issues.pageInfo' }
};

const NUMBER_FIELDS: PaginationField[] = ['page_size', 'start'];

export const styleSpec = (style: string): StyleSpec | undefined =>
	STYLES.find((s) => s.value === style);

/** `Name: value` lines to headers, and back. */
export function parseHeaders(text: string): Record<string, string> {
	const headers: Record<string, string> = {};
	for (const line of text.split('\n')) {
		const at = line.indexOf(':');
		if (at <= 0) continue;
		const name = line.slice(0, at).trim();
		const value = line.slice(at + 1).trim();
		if (name) headers[name] = value;
	}
	return headers;
}

export function headerLines(headers: Record<string, string> | undefined): string {
	return Object.entries(headers ?? {})
		.map(([name, value]) => `${name}: ${value}`)
		.join('\n');
}

/**
 * The Edit form's `pagination.*` fields as an overlay `pagination`, or
 * `null` when no style is chosen. Only the chosen style's fields are kept,
 * so switching styles doesn't leave stray ones behind.
 */
export function paginationFromForm(form: FormData): Pagination | null {
	const read = (name: string) => {
		const value = form.get(`pagination.${name}`);
		return typeof value === 'string' ? value.trim() : '';
	};
	const spec = styleSpec(read('style'));
	if (!spec) return null;
	const pagination: Record<string, unknown> = { style: spec.value };
	for (const field of spec.fields) {
		const value = read(field);
		if (!value) continue;
		pagination[field] = NUMBER_FIELDS.includes(field) ? Number(value) : value;
	}
	for (const field of ['items', 'has_more', 'stop_when'] as const) {
		const value = read(field);
		if (value) pagination[field] = value;
	}
	const headers = parseHeaders(read('headers'));
	if (Object.keys(headers).length) pagination.headers = headers;
	return pagination as Pagination;
}

/** A short description, for the action list. */
export function describePagination(pagination: Pagination): string {
	const style = styleSpec(pagination.style)?.label ?? pagination.style;
	const where = pagination.items ? ` · items in ${pagination.items}` : '';
	return `${style}${where}`;
}

/** The same pagination, ignoring key order and empty headers. */
export function samePagination(
	a: Pagination | null | undefined,
	b: Pagination | null | undefined
): boolean {
	const canonical = (p: Pagination | null | undefined) => {
		if (!p) return 'null';
		const entries = Object.entries(p)
			.filter(
				([k, v]) =>
					v !== null &&
					v !== undefined &&
					!(k === 'headers' && Object.keys(v as object).length === 0)
			)
			.sort(([x], [y]) => x.localeCompare(y));
		return JSON.stringify(entries);
	};
	return canonical(a) === canonical(b);
}

export const CONFIDENCE: Record<string, string> = {
	high: 'Sure',
	medium: 'Likely',
	low: 'A hint only'
};
