import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/portal/v1/notifications');
	if (!data) error(response.status, 'Your notifications couldn’t be loaded.');
	return { notifications: data };
};

export const actions: Actions = {
	/** Marks one read, which also dismisses its banner. */
	read: async (event) => {
		const value = (await event.request.formData()).get('id');
		const id = typeof value === 'string' ? value : '';
		if (!id) return fail(400, { message: 'Which notification?' });
		const { response } = await api(event).POST('/api/portal/v1/notifications/{id}/read', {
			params: { path: { id } }
		});
		if (!response.ok) return fail(response.status, { message: 'It couldn’t be dismissed.' });
		return {};
	},

	readAll: async (event) => {
		await api(event).POST('/api/portal/v1/notifications/read-all');
		return {};
	}
};
