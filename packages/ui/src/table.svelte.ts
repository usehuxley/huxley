// How a table is sorted and paged. `TableView` does both in the browser, for
// lists that load in full; a list the server pages implements `TableState`
// itself, so a sort covers every row and not just the ones on screen.
import { getContext, setContext } from 'svelte';

export type SortDirection = 'asc' | 'desc';
export type SortValue = string | number | boolean | Date | null | undefined;

/** What `Table`, `Th` and `Pager` need to know. */
export interface TableState {
	readonly sortKey: string | null;
	readonly direction: SortDirection;
	/** Sorts by a column: ascending, then descending, then the list's own order. */
	toggle(key: string): void;
	readonly page: number;
	readonly pages: number;
	readonly total: number;
	/** The total is a floor: there are more rows than the server counted. */
	readonly capped?: boolean;
	readonly pageSize: number;
	goTo(page: number): void;
	/** Absent when the number of rows per page is fixed. */
	setPageSize?(size: number): void;
}

export const PAGE_SIZES = [25, 50, 100];

/** The sort after clicking a column's heading. */
export function nextSort(
	key: string,
	current: { key: string | null; direction: SortDirection }
): { key: string | null; direction: SortDirection } {
	if (current.key !== key) return { key, direction: 'asc' };
	if (current.direction === 'asc') return { key, direction: 'desc' };
	return { key: null, direction: 'asc' };
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
const blank = (v: SortValue) =>
	v === null || v === undefined || v === '' || (typeof v === 'number' && Number.isNaN(v));

/** Compares two cells. Blank ones go last, whichever way the column is sorted. */
export function compareCells(a: SortValue, b: SortValue, direction: SortDirection = 'asc'): number {
	if (blank(a) || blank(b)) return Number(blank(a)) - Number(blank(b));
	const order =
		typeof a === 'string' && typeof b === 'string' ? collator.compare(a, b) : Number(a) - Number(b);
	return direction === 'asc' ? order : -order;
}

export class TableView<T> implements TableState {
	sortKey: string | null = $state(null);
	direction: SortDirection = $state('asc');
	pageSize = $state(50);
	#page = $state(1);
	#rows: () => T[];
	#columns: Record<string, (row: T) => SortValue>;

	/** `rows` in the list's own order, and what each sortable column sorts by. */
	constructor(
		rows: () => T[],
		columns: Record<string, (row: T) => SortValue> = {},
		options: { pageSize?: number } = {}
	) {
		this.#rows = rows;
		this.#columns = columns;
		this.pageSize = options.pageSize ?? 50;
	}

	/** Every row, sorted. */
	sorted: T[] = $derived.by(() => {
		const value = this.sortKey === null ? undefined : this.#columns[this.sortKey];
		if (!value) return this.#rows();
		return [...this.#rows()].sort((a, b) => compareCells(value(a), value(b), this.direction));
	});
	total = $derived.by(() => this.#rows().length);
	pages = $derived(Math.max(1, Math.ceil(this.total / this.pageSize)));
	/** The page shown: the last one when filtering leaves fewer. */
	page = $derived(Math.min(this.#page, this.pages));
	/** The rows on this page. */
	shown: T[] = $derived(
		this.sorted.slice((this.page - 1) * this.pageSize, this.page * this.pageSize)
	);

	toggle(key: string) {
		const next = nextSort(key, { key: this.sortKey, direction: this.direction });
		this.sortKey = next.key;
		this.direction = next.direction;
		this.#page = 1;
	}
	goTo(page: number) {
		this.#page = Math.max(1, Math.min(page, this.pages));
	}
	setPageSize(size: number) {
		this.pageSize = size;
		this.#page = 1;
	}
}

const KEY = Symbol('table');
export const provideTable = (state: () => TableState | undefined) => setContext(KEY, state);
export const useTable = () => getContext<(() => TableState | undefined) | undefined>(KEY);

const INTERACTIVE =
	'a, button, input, label, select, textarea, summary, [role="button"], [role="menuitem"]';

/**
 * Opens a row as clicking its name would: the row's `data-row-link`, whether
 * a link or a button. Ctrl, ⌘ and the middle button open a link in a new tab.
 * Clicks on the row's own controls, and ones that end a text selection, don't.
 */
export function openRow(e: MouseEvent) {
	if (e.defaultPrevented || (e.button !== 0 && e.button !== 1)) return;
	const target = e.target;
	if (!(target instanceof Element) || target.closest(INTERACTIVE)) return;
	const link = target.closest('tr')?.querySelector<HTMLElement>('[data-row-link]');
	if (!link) return;
	if (e.button === 0 && window.getSelection()?.type === 'Range') return;
	link.dispatchEvent(
		new MouseEvent('click', {
			bubbles: true,
			cancelable: true,
			view: window,
			ctrlKey: e.ctrlKey || (e.button === 1 && !/Mac/.test(navigator.platform)),
			metaKey: e.metaKey || (e.button === 1 && /Mac/.test(navigator.platform)),
			shiftKey: e.shiftKey
		})
	);
}
