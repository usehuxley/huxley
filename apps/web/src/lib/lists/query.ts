// Lists the server filters (assets, knowledge, clients and providers): their
// search (`?q=`) and filters live in the address, so changing one loads the
// page again, as the engine's lists filter as you type.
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

/** A search typed but not yet applied (applied once typing pauses). */
let pending: { q: string; timer: ReturnType<typeof setTimeout> } | undefined;

/**
 * Loads this list again with the changed filters, leaving focus and scroll
 * alone. A search still waiting goes with them, unless `changes` sets `q`.
 * With `push`, Back returns to the list as it was.
 */
export function refilter(
	changes: Record<string, string | undefined>,
	{ push = false }: { push?: boolean } = {}
): void {
	if (pending) {
		clearTimeout(pending.timer);
		changes = { q: pending.q, ...changes };
		pending = undefined;
	}
	// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, with a new query
	void goto(withQuery(page.url, changes), { replace: !push, reset: false });
}

/** Searches for `q` once typing pauses. */
export function searchSoon(q: string, ms = 300) {
	if (pending) clearTimeout(pending.timer);
	pending = { q, timer: setTimeout(() => refilter({}), ms) };
}
