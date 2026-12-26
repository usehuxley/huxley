import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The databases `orgId` can query (of `family`: `sql`, the default,
 * `redis` or `nosql`), with their connections (for the steps' pickers, ADR-143). */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const asked = query.get('family');
	const family = asked === 'redis' || asked === 'nosql' ? asked : 'sql';
	const { data } = await api(event).GET('/api/v1/integrations/databases', {
		params: { query: { orgId: query.get('orgId') ?? '', family } }
	});
	return json(data ?? []);
};
