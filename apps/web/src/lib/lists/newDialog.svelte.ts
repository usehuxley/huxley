import { replaceState } from '$app/navigation';
import { page } from '$app/state';
import { untrack } from 'svelte';
import { NEW_PARAM, wantsNew } from './projects.ts';

/**
 * Opens a list page's New … dialog when the address asks for it
 * (`?new=1`, e.g. from a project page's New Workflow), then drops `new`
 * from the address so it doesn't open again. `?project=` stays: the dialog
 * starts with that project (OrgProjectFields). Call while the page's
 * component is set up.
 */
export function openFromAddress(open: () => void) {
	$effect(() => {
		if (!wantsNew(page.url)) return;
		untrack(open);
		const rest = [...page.url.searchParams]
			.filter(([name]) => name !== NEW_PARAM)
			.map(([name, value]) => `${encodeURIComponent(name)}=${encodeURIComponent(value)}`)
			.join('&');
		const to = `${page.url.pathname}${rest ? `?${rest}` : ''}`;
		const state = untrack(() => page.state);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, less `new`
		void replaceState(to, state);
	});
}
