import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs } from '#lib/dev/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

/** The iteration running today, if any. */
function current(iterations: { id: string; startsOn: string; endsOn: string }[]) {
	const today = new Date().toISOString().slice(0, 10);
	return iterations.find((i) => i.startsOn <= today && today <= i.endsOn)?.id;
}

export const load: PageServerLoad = async (event) => {
	const p = event.url.searchParams;
	const refs = await devRefs(event);
	// The current iteration unless another (or `all`) is picked.
	const picked = p.get('iteration');
	const iterationId = picked === 'all' ? undefined : (picked ?? current(refs.iterations));
	const filter = {
		iterationId,
		epicId: p.get('epic') || undefined,
		ownerId: p.get('owner') || undefined,
		orgId: p.get('org') || undefined,
		limit: 1000
	};
	const stories = await api(event).GET('/api/v1/dev/stories', { params: { query: filter } });
	if (!stories.data) error(stories.response.status, 'You can’t see development work.');
	const { user } = await event.parent();
	return {
		stories: stories.data,
		refs,
		filter: { ...filter, iteration: iterationId ?? 'all' },
		canWrite: user.grantedPermissions.includes('dev:write')
	};
};

export const actions: Actions = {
	move: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/move', {
			params: { path: { id } },
			body: {
				stateId: formString(form, 'stateId'),
				afterId: formString(form, 'afterId') || null,
				beforeId: formString(form, 'beforeId') || null
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not move it.') });
		}
		return { moved: true };
	}
};
