import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	advisoryAccess(user);
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const mine = params.get('mine') === 'on';
	const open = params.get('all') !== 'on';
	const { data, response } = await api(event).GET('/api/v1/advisory/alignment-reviews', {
		params: { query: { open, assigneeId: mine ? user.id : undefined, q: q || undefined } }
	});
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load reviews.');
	return { reviews: data, filters: { q, mine, all: !open } };
};
