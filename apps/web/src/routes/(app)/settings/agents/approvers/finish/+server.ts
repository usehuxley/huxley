import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Finishes enrolling with the browser's signed statement and wrapped seed. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	// Passed through untouched; the API checks both signatures.
	const { data, error, response } = await api(event).POST('/api/v1/agents/approvers/enrol/finish', {
		body: body as never
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not enrol.') },
			{ status: response.status }
		);
	}
	return json(data, { status: 201 });
};
