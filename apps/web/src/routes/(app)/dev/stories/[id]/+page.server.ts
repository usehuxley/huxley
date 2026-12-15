import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs, inputOf, storyOf } from '#lib/dev/server.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const path = { params: { path: { id: event.params.id } } };
	const [story, refs] = await Promise.all([
		api(event).GET('/api/v1/dev/stories/{id}', path),
		devRefs(event)
	]);
	if (story.response.status === 404) error(404, 'Story not found.');
	if (!story.data) error(story.response.status, 'Could not load the story.');
	const { user } = await event.parent();
	return { story: story.data, refs, canWrite: user.grantedPermissions.includes('dev:write') };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const version = Number(formString(form, 'version'));
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...storyOf(form), version }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the story.'),
				errors: fieldErrors(problem)
			});
		}
		return { saved: true };
	},
	move: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/move', {
			params: { path: { id: event.params.id } },
			body: { stateId: formString(form, 'stateId') }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not move it.') });
		}
		return { moved: true };
	},
	archive: async (event) => {
		const form = await event.request.formData();
		const { data: story } = await api(event).GET('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!story) error(404, 'Story not found.');
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...inputOf(story), archived: form.get('archived') === 'true' }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return { archived: data.archived };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		}
		redirect(303, '/dev/stories');
	}
};
