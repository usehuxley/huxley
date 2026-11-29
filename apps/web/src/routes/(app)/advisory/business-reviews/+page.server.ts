import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	advisoryAccess(user);
	const params = event.url.searchParams;
	const mine = params.get('mine') === 'on';
	const upcoming = params.get('all') !== 'on';
	const { data, response } = await api(event).GET('/api/v1/advisory/business-reviews', {
		params: { query: { upcoming, ownerId: mine ? user.id : undefined } }
	});
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load reviews.');
	return { reviews: data, filters: { mine, all: !upcoming } };
};
