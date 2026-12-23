import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/v1/tags');
	if (!data) error(503, 'Could not load tags.');
	return { tags: data };
};

export const actions: Actions = {
	createTag: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/tags', {
			body: {
				name: formString(form, 'name'),
				color: formString(form, 'color') || 'neutral',
				description: ''
			}
		});
		if (response.status !== 201) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not create the tag.')
			});
		}
		return { message: 'Tag created.' };
	},

	deleteTag: async (event) => {
		const form = await event.request.formData();
		const { response } = await api(event).DELETE('/api/v1/tags/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (response.status !== 204)
			return fail(response.status, { message: 'Could not delete the tag.' });
		return { message: 'Tag deleted.' };
	}
};
