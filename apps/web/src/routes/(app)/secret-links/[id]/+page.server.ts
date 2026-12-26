import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/secret-links/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data)
		error(
			response.status === 404 ? 404 : response.status === 403 ? 403 : 503,
			'Could not load the link.'
		);
	return { detail: data };
};

export const actions: Actions = {
	expire: async (event) => {
		const { error: e, response } = await api(event).POST('/api/v1/secret-links/{id}/expire', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not expire it.') });
		return { message: 'Expired: its secret is deleted.' };
	},
	delete: async (event) => {
		const { error: e, response } = await api(event).DELETE('/api/v1/secret-links/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not delete it.') });
		redirect(303, '/secret-links');
	}
};
