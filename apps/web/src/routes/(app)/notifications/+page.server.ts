import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	event.depends('app:notifications');
	const client = api(event);
	const cursor = event.url.searchParams.get('cursor') ?? undefined;
	const feed = await client.GET('/api/v1/notifications', {
		params: { query: { cursor, limit: 50 } }
	});
	if (!feed.data) error(503, 'Could not load your notifications.');
	const { user } = await event.parent();
	return { feed: feed.data, canSend: user.grantedPermissions.includes('notification:send') };
};

export const actions: Actions = {
	read: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response } = await api(event).POST('/api/v1/notifications/{id}/read', {
			params: { path: { id } }
		});
		if (response.status !== 204)
			return fail(response.status, { message: 'Could not mark it read.' });
		return {};
	},

	readAll: async (event) => {
		await api(event).POST('/api/v1/notifications/read-all');
		return {};
	}
};
