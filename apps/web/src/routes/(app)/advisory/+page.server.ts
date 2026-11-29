import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	advisoryAccess(user);
	const mine = event.url.searchParams.get('all') !== 'on';
	const { data, response } = await api(event).GET('/api/v1/advisory/workload', {
		params: { query: { mine } }
	});
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the workload.');
	return { work: data, mine };
};
