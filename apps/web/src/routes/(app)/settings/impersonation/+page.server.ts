import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

/**
 * Impersonation (ADR-144, sc-329): a picker of the staff you may
 * impersonate (it needs only `user:impersonate`, not `user:read`), and the
 * impersonations going on now, with Force End.
 */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	// The API closes all of this while impersonating.
	if (user.impersonation) return { blocked: true as const };
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	const canImpersonate = user.grantedPermissions.includes('user:impersonate');
	const client = api(event);
	const [candidates, active] = await Promise.all([
		canImpersonate
			? client.GET('/api/v1/impersonation/candidates', {
					params: { query: { q: q || undefined } }
				})
			: null,
		client.GET('/api/v1/impersonation/active')
	]);
	if (active.response.status === 403) error(403, 'You can’t impersonate anyone.');
	if (!active.data) error(503, 'Could not load the impersonations.');
	return {
		blocked: false as const,
		q,
		canImpersonate,
		candidates: candidates?.data ?? [],
		active: active.data
	};
};

export const actions: Actions = {
	end: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const { error: problem, response } = await api(event).POST('/api/v1/impersonation/{id}/end', {
			params: { path: { id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not end the impersonation.')
			});
		}
		return { message: 'The impersonation ended.' };
	}
};
