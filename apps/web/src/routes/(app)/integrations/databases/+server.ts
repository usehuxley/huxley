import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The databases `orgId` can query, with their connections (for the SQL
 * steps' pickers, ADR-143). */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const { data } = await api(event).GET('/api/v1/integrations/databases', {
		params: { query: { orgId: query.get('orgId') ?? '', family: 'sql' } }
	});
	return json(data ?? []);
};
