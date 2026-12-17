import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const cursor = event.url.searchParams.get('cursor') ?? undefined;
	const [sent, options] = await Promise.all([
		api(event).GET('/api/v1/announcements', { params: { query: { cursor, limit: 50 } } }),
		api(event).GET('/api/v1/announcements/options')
	]);
	if (!sent.data) error(sent.response.status, 'You can’t see sent notifications.');
	const o = options.data;
	// Names for the audiences.
	const names: [string, string][] = o
		? [...o.teams, ...o.roles, ...o.users, ...o.clients].map((x) => [x.id, x.name])
		: [];
	return { sent: sent.data, names };
};
