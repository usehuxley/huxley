import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Projects you can see whose name (or company's) matches `q`, for a SearchField. */
export const GET: RequestHandler = async (event) => {
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	if (!q) return json([]);
	const orgId = event.url.searchParams.get('org') || undefined;
	const { data } = await api(event).GET('/api/v1/projects', {
		params: { query: { q, orgId } }
	});
	const found = (data ?? []).slice(0, 10).map((p) => ({
		id: p.id,
		label: p.name,
		detail: p.orgName
	}));
	return json(found, { headers: { 'cache-control': 'private, no-store' } });
};
