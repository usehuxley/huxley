import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Approves a one-off (ad-hoc) run on the company's devices, for that run. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as { approval?: unknown } | null;
	if (!body?.approval) return json({ message: 'Invalid request.' }, { status: 400 });
	const { data, error, response } = await api(event).POST(
		'/api/portal/v1/agents/approvals/adhoc/{id}',
		{
			params: { path: { id: event.params.id ?? '' } },
			body: { approval: body.approval as never }
		}
	);
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not approve it.' }, { status: response.status });
	}
	return json(data, { status: 201 });
};
