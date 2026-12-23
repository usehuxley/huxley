import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Binds one of the company's vault items to a script's bound secret. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as {
		scriptId?: string;
		slot?: string;
		itemId?: string;
	} | null;
	if (!body?.scriptId || !body.slot || !body.itemId) {
		return json({ message: 'Choose a script, a secret and a vault item.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/portal/v1/agents/bindings', {
		body: { scriptId: body.scriptId, slot: body.slot, itemId: body.itemId }
	});
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not bind it.' }, { status: response.status });
	}
	return json(data, { status: 201 });
};
