import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Runs the script on devices (with a passkey confirmation for large runs). */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/v1/agents/tasks', {
		// Passed through; the API checks it, and each device checks again.
		body: { ...body, scriptId: event.params.id ?? '' } as never
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not run it.') },
			{ status: response.status }
		);
	}
	return json(data, { status: 201 });
};
