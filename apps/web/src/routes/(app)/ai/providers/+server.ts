import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The AI providers `orgId` can use, with their connections (for model
 * pickers), optionally only those that can do `use`. */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const use = query.get('use');
	const { data } = await api(event).GET('/api/v1/integrations/ai/providers', {
		params: {
			query: {
				orgId: query.get('orgId') ?? '',
				use: use === 'chat' || use === 'embeddings' ? use : undefined
			}
		}
	});
	return json(data ?? []);
};
