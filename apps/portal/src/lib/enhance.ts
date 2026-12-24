// `use:enhance` for pages that keep state in their address: a list's search
// (`?q=`), filters and paging, a settings page's `?org=`, a record's `?tab=`.
// Their forms post to a plain `?/action`, which leaves that query out, and
// SvelteKit's `update()` follows a result to where the form was sent: after
// every save the page went back to its defaults (sc-219, sc-284, sc-302).
// This `enhance` stays on the page as it is now instead. The lint rule
// `huxley/keep-query-on-actions` asks for it on route pages that read their
// query.
import { page } from '$app/state';
import { enhance as kitEnhance, type SubmitFunction } from '$app/forms';

type Callback = Exclude<Awaited<ReturnType<SubmitFunction>>, void>;
type UpdateOptions = Parameters<Parameters<Callback>[0]['update']>[0];

/**
 * Like `$app/forms`' `enhance`, written the same way (`use:enhance`, or
 * `use:enhance={submit}`), except that `update()` applies the result to the
 * page as it is now, with its query, rather than going to the address the
 * form was posted to. Redirects, and forms posting to another page, still
 * go where they lead.
 */
export function enhance<
	Success extends Record<string, unknown> | undefined,
	Failure extends Record<string, unknown> | undefined
>(form: HTMLFormElement, submit: SubmitFunction<Success, Failure> = () => {}) {
	return kitEnhance<Success, Failure>(form, async (input) => {
		const after = await submit(input);
		// A form posting to another page's action still goes there.
		const here = input.action.pathname === location.pathname;
		return async (opts) => {
			const update = (options?: UpdateOptions) =>
				opts.update(here ? { navigate: false, ...options } : options);
			if (after) await after({ ...opts, update });
			else await update();
		};
	});
}

/**
 * A form action on this page that keeps its query, e.g. `?org=…&/save`, for
 * a plain (not enhanced) form, or one whose page you leave the query on.
 */
export function act(
	name: string,
	url: { searchParams: Iterable<[string, string]> } = page.url
): string {
	const kept = new URLSearchParams(
		[...url.searchParams].filter(([k]) => !k.startsWith('/'))
	).toString();
	return `?${kept ? `${kept}&` : ''}/${name}`;
}
