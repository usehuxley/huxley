import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Asks the AI provider why a failed run failed. Nothing is saved. */
export const POST: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).POST('/api/v1/runs/{id}/explain', {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not explain it.') },
			{ status: response.status === 404 ? 404 : 409 }
		);
	}
	return json(data, { headers: { 'cache-control': 'private, no-store' } });
};
