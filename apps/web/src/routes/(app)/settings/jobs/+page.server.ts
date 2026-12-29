import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [dead, queue] = await Promise.all([
		client.GET('/api/v1/jobs/dead'),
		client.GET('/api/v1/jobs/queue')
	]);
	if (dead.response.status === 403) error(403, 'You do not have access to workflow jobs.');
	if (!dead.data || !queue.data?.detail) error(503, 'Could not load workflow jobs.');
	return { jobs: dead.data, queue: queue.data.detail };
};

export const actions: Actions = {
	retry: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/jobs/{id}/retry', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not retry it.') });
		}
		return { message: data.retried ? 'Queued again.' : 'It was no longer set aside.' };
	}
};
