// Lists the server filters (assets, knowledge, clients and providers): their
// search and filters live in the address, so changing one loads the page
// again, as the engine's lists filter as you type.
import { goto } from '$app/navigation';
import { page } from '$app/state';

/** The address with some query parameters changed (blank removes one), back on the first page. */
export function withQuery(
	url: { pathname: string; search: string },
	changes: Record<string, string | undefined>
): string {
	const params = new URLSearchParams(url.search);
	params.delete('page');
	for (const [key, value] of Object.entries(changes)) {
		if (value) params.set(key, value);
		else params.delete(key);
	}
	const query = params.toString();
	return `${url.pathname}${query ? `?${query}` : ''}`;
}

/** Loads this list again with the changed filters, leaving focus and scroll alone. */
export function refilter(changes: Record<string, string | undefined>): void {
	// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, with a new query
	void goto(withQuery(page.url, changes), { replace: true, reset: false });
}

/** Calls `run` once typing pauses. */
export function debounce<A extends unknown[]>(run: (...args: A) => void, ms = 300) {
	let timer: ReturnType<typeof setTimeout> | undefined;
	return (...args: A) => {
		clearTimeout(timer);
		timer = setTimeout(() => run(...args), ms);
	};
}
