import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Approves a script version for the company's devices. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as { approval?: unknown } | null;
	if (!body?.approval) return json({ message: 'Invalid request.' }, { status: 400 });
	const { data, error, response } = await api(event).POST(
		'/api/portal/v1/agents/approvals/scripts/{script_id}/versions/{version}',
		{
			params: {
				path: { script_id: event.params.script ?? '', version: Number(event.params.version) }
			},
			body: { approval: body.approval as never }
		}
	);
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not approve it.' }, { status: response.status });
	}
	return json(data, { status: 201 });
};
