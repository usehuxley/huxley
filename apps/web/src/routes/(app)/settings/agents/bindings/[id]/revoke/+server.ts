import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Revokes the binding: runs stop using it at once. */
export const POST: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).POST('/api/v1/agents/bindings/{id}/revoke', {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not revoke it.') },
			{ status: response.status }
		);
	}
	return json(data);
};
