import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The knowledge editor's preview: markdown rendered (and made safe) by the API. */
export const POST: RequestHandler = async (event) => {
	const { body } = (await event.request.json()) as { body?: unknown };
	const { data, response } = await api(event).POST('/api/v1/engine-projects/{id}/preview', {
		params: { path: { id: event.params.id ?? '' } },
		body: { body: typeof body === 'string' ? body : '' }
	});
	return json(data ?? { html: '' }, { status: data ? 200 : response.status });
};
