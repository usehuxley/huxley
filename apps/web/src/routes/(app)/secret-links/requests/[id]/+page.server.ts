import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

const PRIVATE = { 'cache-control': 'no-store, private', 'referrer-policy': 'no-referrer' };

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/secret-requests/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data)
		error(
			response.status === 404 ? 404 : response.status === 403 ? 403 : 503,
			'Could not load the request.'
		);
	return { request: data };
};

export const actions: Actions = {
	// What the client sent, shown on this page only (audited).
	reveal: async (event) => {
		event.setHeaders(PRIVATE);
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/secret-requests/{id}/reveal', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return fail(response.status, { message: problemMessage(e, 'Could not reveal it.') });
		return { revealed: data };
	},
	save: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name');
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/secret-requests/{id}/save', {
			params: { path: { id: event.params.id } },
			body: { name: name || null }
		});
		if (!data) return fail(response.status, { message: problemMessage(e, 'Could not save it.') });
		return { message: 'Saved to the vault, and deleted from here.' };
	},
	close: async (event) => {
		const { error: e, response } = await api(event).POST('/api/v1/secret-requests/{id}/close', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not close it.') });
		return { message: 'Closed: its link no longer works.' };
	},
	delete: async (event) => {
		const { error: e, response } = await api(event).DELETE('/api/v1/secret-requests/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not delete it.') });
		redirect(303, '/secret-links');
	}
};
