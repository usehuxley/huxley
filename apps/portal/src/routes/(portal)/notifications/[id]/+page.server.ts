import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const { data, response } = await client.GET('/api/portal/v1/notifications/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(response.status, 'Notification not found.');
	// Reading it marks it read, which takes its banner down.
	if (!data.readAt) {
		await client
			.POST('/api/portal/v1/notifications/{id}/read', { params: { path: { id: data.id } } })
			.catch(() => undefined);
	}
	return { notice: data };
};
