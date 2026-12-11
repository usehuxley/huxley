import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** A knowledge page of the project, with its markdown body. */
export const GET: RequestHandler = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/engine-projects/{id}/pages/{slug}', {
		params: { path: { id: event.params.id ?? '', slug: event.params.slug ?? '' } }
	});
	return json(data ?? null, { status: data ? 200 : response.status });
};
