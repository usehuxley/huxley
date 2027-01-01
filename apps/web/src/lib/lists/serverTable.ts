// Lists the server sorts and pages (tickets, assets, users, dataset rows):
// the sort, page and page size live in the address, like their filters.
import { nextSort, PAGE_SIZES, type SortDirection, type TableState } from '@usehuxley/ui';
import { refilter } from './query.ts';

/** What the address asks for: `?sort=-name&page=2&size=100`. */
export function tableQuery(params: URLSearchParams): { sort: string; page: number; size: number } {
	const size = Number(params.get('size'));
	return {
		sort: params.get('sort') ?? '',
		page: Math.max(1, Math.floor(Number(params.get('page'))) || 1),
		size: PAGE_SIZES.includes(size) ? size : 50
	};
}

/** The field a `sort` names, and which way. */
export function readSort(sort: string): { key: string | null; direction: SortDirection } {
	if (!sort) return { key: null, direction: 'asc' };
	return sort.startsWith('-')
		? { key: sort.slice(1), direction: 'desc' }
		: { key: sort, direction: 'asc' };
}

/** The `sort` after clicking a heading; undefined for the list's own order. */
export function toggleSort(key: string, sort: string): string | undefined {
	const next = nextSort(key, readSort(sort));
	return next.key === null ? undefined : `${next.direction === 'desc' ? '-' : ''}${next.key}`;
}

/** A `Table`'s view of a list the server sorted and paged. */
export function serverTable(list: {
	sort: string;
	page: number;
	size: number;
	total: number;
	capped?: boolean;
}): TableState {
	const { key, direction } = readSort(list.sort);
	return {
		sortKey: key,
		direction,
		page: list.page,
		pages: Math.max(1, Math.ceil(list.total / list.size)),
		total: list.total,
		capped: list.capped,
		pageSize: list.size,
		toggle: (k) => refilter({ sort: toggleSort(k, list.sort) }),
		goTo: (page) => refilter({ page: page > 1 ? String(page) : undefined }, { push: true }),
		setPageSize: (size) => refilter({ size: size === 50 ? undefined : String(size) })
	};
}
