import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** An AI provider's models, as `orgId` would use them (for model pickers):
 * as last listed, or listed now with `refresh=true`. */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const { data, error: problem } = await api(event).GET('/api/v1/integrations/ai/models', {
		params: {
			query: {
				orgId: query.get('orgId') ?? '',
				integration: query.get('integration') ?? '',
				connection: query.get('connection') || undefined,
				refresh: query.get('refresh') === 'true'
			}
		}
	});
	if (!data) {
		return json({ models: [], error: problemMessage(problem, 'Could not list the models.') });
	}
	return json({
		models: data.models,
		fetchedAt: data.fetchedAt ?? null,
		error: data.error ?? null
	});
};
