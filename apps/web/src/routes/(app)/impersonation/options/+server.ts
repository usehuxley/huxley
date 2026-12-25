import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/**
 * Checks you may impersonate someone (ADR-144) and starts the passkey check
 * for it: `{ userId }` or `{ portalAccountId }`.
 */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as {
		userId?: string;
		portalAccountId?: string;
	} | null;
	const { data, error, response } = await api(event).POST('/api/v1/impersonation/options', {
		body: { userId: body?.userId ?? null, portalAccountId: body?.portalAccountId ?? null }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not start impersonating.') },
			{ status: response.status }
		);
	}
	return json(data, { headers: { 'cache-control': 'no-store' } });
};
