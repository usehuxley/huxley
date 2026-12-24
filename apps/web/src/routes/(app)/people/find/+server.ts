import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Active people whose name or email contains `q`, for a SearchField
 * (sc-284): needs `user:read`, like the people list. */
export const GET: RequestHandler = async (event) => {
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	if (!q) return json([]);
	const { data } = await api(event).GET('/api/v1/users', {
		params: { query: { q, kind: 'human', limit: 25 } }
	});
	const found = (data?.items ?? [])
		.filter((u) => u.status === 'active')
		.slice(0, 10)
		.map((u) => ({ id: u.id, label: u.displayName, detail: u.email }));
	return json(found, { headers: { 'cache-control': 'private, no-store' } });
};
