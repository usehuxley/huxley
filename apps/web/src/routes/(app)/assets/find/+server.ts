import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * Assets to link from a ticket, for SearchField: in use, matching `q`, of
 * `org` if given, leaving out the ids in `exclude` (comma-separated: those
 * already linked).
 */
export const GET: RequestHandler = async (event) => {
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	if (q.length < 2) return json([]);
	const orgId = event.url.searchParams.get('org') || undefined;
	const exclude = new Set((event.url.searchParams.get('exclude') ?? '').split(',').filter(Boolean));
	const { data } = await api(event).GET('/api/v1/assets', {
		params: { query: { q, orgId, inUse: true, limit: Math.min(8 + exclude.size, 100) } }
	});
	const found = (data?.items ?? [])
		.filter((a) => !exclude.has(a.id))
		.slice(0, 8)
		.map((a) => ({
			id: a.id,
			label: a.name,
			detail: a.serialNumber ? `${a.typeName} · ${a.serialNumber}` : a.typeName
		}));
	return json(found, { headers: { 'cache-control': 'private, no-store' } });
};
