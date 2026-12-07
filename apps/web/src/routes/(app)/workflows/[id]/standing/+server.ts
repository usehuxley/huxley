import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Records a standing approval with the person's passkey confirmation. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/v1/agents/standing-approvals', {
		// Passed through; the API checks the passkey over exactly these limits.
		body: { ...body, workflowId: event.params.id ?? '' } as never
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not save it.') },
			{ status: response.status }
		);
	}
	return json(data, { status: 201 });
};
