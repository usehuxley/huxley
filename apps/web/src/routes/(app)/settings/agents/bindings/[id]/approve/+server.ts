import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** What approving the binding takes: its statement and the caller's approver key. */
export const GET: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).GET('/api/v1/agents/bindings/{id}', {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not load the binding.') },
			{ status: response.status }
		);
	}
	return json(data);
};

/** Records the browser's approval of the binding. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as {
		approval?: Record<string, never>;
	} | null;
	if (!body?.approval) return json({ message: 'Invalid request.' }, { status: 400 });
	const { data, error, response } = await api(event).POST('/api/v1/agents/bindings/{id}/approve', {
		params: { path: { id: event.params.id ?? '' } },
		body: { approval: body.approval }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not approve it.') },
			{ status: response.status }
		);
	}
	return json(data, { status: 201 });
};
