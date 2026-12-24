import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Binds a vault item to a script's bound secret for one organization's devices. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as {
		scriptId?: string;
		slot?: string;
		orgId?: string;
		itemId?: string;
	} | null;
	if (!body?.scriptId || !body.slot || !body.orgId || !body.itemId) {
		return json({ message: 'Choose a secret, an organization and a vault item.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/v1/agents/bindings', {
		body: { scriptId: body.scriptId, slot: body.slot, orgId: body.orgId, itemId: body.itemId }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not bind it.') },
			{ status: response.status }
		);
	}
	return json(data, { status: 201 });
};
