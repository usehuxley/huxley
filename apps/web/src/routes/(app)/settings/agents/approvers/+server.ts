import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Starts enrolling the signed-in user as an approver at a provider. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as { orgId?: string } | null;
	const { data, error, response } = await api(event).POST('/api/v1/agents/approvers/enrol', {
		body: { orgId: body?.orgId ?? '' }
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not start enrolling.') },
			{ status: response.status }
		);
	}
	return json(data, { headers: { 'cache-control': 'no-store' } });
};
