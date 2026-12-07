import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Whether a run needs the person's passkey, and the statement to sign. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/v1/agents/tasks/confirm', {
		body: { ...body, scriptId: event.params.id ?? '' } as never
	});
	if (!response.ok) {
		return json(
			{ message: problemMessage(error, 'Could not check the run.') },
			{ status: response.status }
		);
	}
	return json(data ?? null, { headers: { 'cache-control': 'no-store' } });
};
