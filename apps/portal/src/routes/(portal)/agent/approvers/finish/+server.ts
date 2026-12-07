import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Finishes enrolling with the signed statement and the wrapped key. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as unknown;
	if (!body || typeof body !== 'object') {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST(
		'/api/portal/v1/agents/approvers/enrol/finish',
		{ body: body as never }
	);
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not enrol.' }, { status: response.status });
	}
	return json(data, { status: 201 });
};
