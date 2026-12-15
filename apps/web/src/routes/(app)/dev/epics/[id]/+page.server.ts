import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs, epicOf } from '#lib/dev/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const id = event.params.id;
	const client = api(event);
	const [epic, stories, refs] = await Promise.all([
		client.GET('/api/v1/dev/epics/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/dev/stories', { params: { query: { epicId: id, limit: 1000 } } }),
		devRefs(event)
	]);
	if (epic.response.status === 404) error(404, 'Epic not found.');
	if (!epic.data || !stories.data) error(epic.response.status, 'Could not load the epic.');
	const { user } = await event.parent();
	return {
		epic: epic.data,
		stories: stories.data,
		refs,
		canWrite: user.grantedPermissions.includes('dev:write')
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/epics/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...epicOf(form), version: Number(formString(form, 'version')) }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { saved: true };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/epics/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		}
		redirect(303, '/dev/epics');
	}
};
