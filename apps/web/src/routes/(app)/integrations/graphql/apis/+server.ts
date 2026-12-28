import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The GraphQL APIs `orgId`'s workflows can call, with their connections
 * (for the GraphQL request step's picker, sc-356). */
export const GET: RequestHandler = async (event) => {
	const { data } = await api(event).GET('/api/v1/integrations/graphql/apis', {
		params: { query: { orgId: event.url.searchParams.get('orgId') ?? '' } }
	});
	return json(data ?? []);
};
