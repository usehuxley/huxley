// `use:enhance` for list pages. Their search (`?q=`), filters and paging live
// in the address, and their forms post to a plain `?/action`, which leaves
// that query out. SvelteKit's `update()` follows a result to where the form
// was sent, so after every save the list went back to the unfiltered page
// (sc-219). This `enhance` stays on the page as it is now instead.
import { enhance as kitEnhance, type SubmitFunction } from '$app/forms';

type Callback = Exclude<Awaited<ReturnType<SubmitFunction>>, void>;
type UpdateOptions = Parameters<Parameters<Callback>[0]['update']>[0];

/**
 * Like `$app/forms`' `enhance`, written the same way (`use:enhance`, or
 * `use:enhance={submit}`), except that `update()` applies the result to the
 * page as it is now, with its search and filters, rather than going to the
 * address the form was posted to. Redirects are still followed.
 */
export function enhance<
	Success extends Record<string, unknown> | undefined,
	Failure extends Record<string, unknown> | undefined
>(form: HTMLFormElement, submit: SubmitFunction<Success, Failure> = () => {}) {
	return kitEnhance<Success, Failure>(form, async (input) => {
		const after = await submit(input);
		return async (opts) => {
			const update = (options?: UpdateOptions) => opts.update({ navigate: false, ...options });
			if (after) await after({ ...opts, update });
			else await update();
		};
	});
}
