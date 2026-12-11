import { describe, expect, it } from 'vitest';
import {
	describePagination,
	headerLines,
	paginationFromForm,
	parseHeaders,
	samePagination
} from './pagination.ts';

const form = (fields: Record<string, string>) => {
	const data = new FormData();
	for (const [name, value] of Object.entries(fields)) data.set(`pagination.${name}`, value);
	return data;
};

describe('paginationFromForm', () => {
	it('is null without a style', () => {
		expect(paginationFromForm(form({ style: '', next: 'x' }))).toBeNull();
	});

	it("keeps only the chosen style's fields, with numbers as numbers", () => {
		expect(
			paginationFromForm(
				form({
					style: 'page',
					param: 'page',
					page_size: '1000',
					size_param: 'pageSize',
					next: '@odata.nextLink',
					items: ' ',
					has_more: 'has_more'
				})
			)
		).toEqual({
			style: 'page',
			param: 'page',
			page_size: 1000,
			size_param: 'pageSize',
			has_more: 'has_more'
		});
	});

	it('reads headers as name: value lines', () => {
		expect(
			paginationFromForm(
				form({ style: 'link_header', headers: 'pagination-type: forward-only\nbad line' })
			)
		).toEqual({ style: 'link_header', headers: { 'pagination-type': 'forward-only' } });
	});
});

describe('headers', () => {
	it('round-trip', () => {
		const headers = { 'pagination-type': 'forward-only', 'X-A': 'b: c' };
		expect(parseHeaders(headerLines(headers))).toEqual(headers);
	});
});

describe('samePagination', () => {
	it('ignores key order and empty headers', () => {
		expect(
			samePagination(
				{ style: 'next_url', next: 'a', items: 'value' },
				{ items: 'value', next: 'a', style: 'next_url', headers: {} }
			)
		).toBe(true);
		expect(samePagination({ style: 'link_header' }, null)).toBe(false);
	});
});

describe('describePagination', () => {
	it('names the style and where the items are', () => {
		expect(describePagination({ style: 'offset', param: 'skip', items: 'results' })).toBe(
			'Offset · items in results'
		);
	});
});
