import { error, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** An organization's pushed tunnel allowlist (the signed one and the
 * draft) as `allowlist.json`, for `huxley-root tunnel-sign --state
 * allowlist.json` (ADR-151). */
export const GET: RequestHandler = async (event) => {
	const orgId = event.url.searchParams.get('orgId') ?? '';
	const {
		data,
		error: problem,
		response
	} = await api(event).GET('/api/v1/agents/tunnels/allowlists/{org_id}', {
		params: { path: { org_id: orgId } }
	});
	if (!response.ok) {
		error(response.status, problemMessage(problem, 'Could not load the allowlist.'));
	}
	if (!data?.draft) error(404, 'There is no draft to sign.');
	return new Response(JSON.stringify(data, null, 2), {
		headers: {
			'content-type': 'application/json',
			'content-disposition': 'attachment; filename="allowlist.json"',
			'cache-control': 'no-store'
		}
	});
};
