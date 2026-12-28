import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** A GraphQL API's queries and mutations, introspected through the
 * connection `orgId`'s workflows would use (sc-356): `{ schema }`, or
 * `{ schema: null, message }` when it can't be read. Never cached. */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const connection = query.get('connection');
	const { data, error } = await api(event).GET('/api/v1/integrations/graphql/schema', {
		params: {
			query: {
				orgId: query.get('orgId') ?? '',
				api: query.get('api') ?? '',
				...(connection ? { connection } : {})
			}
		}
	});
	const headers = { 'cache-control': 'no-store' };
	if (data) return json({ schema: data, message: null }, { headers });
	return json(
		{ schema: null, message: problemMessage(error, 'Couldn’t read the schema.') },
		{ headers }
	);
};
