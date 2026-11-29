import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	advisoryAccess(user);
	const { data, response } = await api(event).GET('/api/v1/advisory/business-reviews/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(response.status === 404 ? 404 : 503, 'No such review.');
	return { review: data };
};
