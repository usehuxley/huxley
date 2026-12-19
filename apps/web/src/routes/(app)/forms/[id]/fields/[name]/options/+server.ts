import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * A form field's looked-up choices, for the organization it's filled in
 * for: with the answers its lookup reads, and `refresh` to skip the cache.
 */
export const GET: RequestHandler = async (event) => {
	const { id = '', name = '' } = event.params;
	const search = event.url.searchParams;
	const orgId = search.get('orgId') || undefined;
	const answers = search.get('answers') ?? undefined;
	const refresh = search.get('refresh') === 'true' ? true : undefined;
	const { data, response } = await api(event).GET('/api/v1/forms/{id}/fields/{name}/options', {
		params: { path: { id, name }, query: { orgId, answers, refresh } }
	});
	if (!data) return json([], { status: response.status });
	return json(data, { headers: { 'cache-control': 'private, no-store' } });
};
