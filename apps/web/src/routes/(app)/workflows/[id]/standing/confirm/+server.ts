import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The statement to sign for a standing approval of this workflow. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST(
		'/api/v1/agents/standing-approvals/confirm',
		{ body: { ...body, workflowId: event.params.id ?? '' } as never }
	);
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not start it.') },
			{ status: response.status }
		);
	}
	return json(data, { headers: { 'cache-control': 'no-store' } });
};
