import { error, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The provider's policy state (the current policy and the next draft) as
 * `policy.json`, for `huxley-root sign --state policy.json`. */
export const GET: RequestHandler = async (event) => {
	const orgId = event.url.searchParams.get('orgId') ?? '';
	const {
		data,
		error: problem,
		response
	} = await api(event).GET('/api/v1/agents/policy', {
		params: { query: { orgId } }
	});
	if (!data) error(response.status, problemMessage(problem, 'Could not load the policy.'));
	return new Response(JSON.stringify(data, null, 2), {
		headers: {
			'content-type': 'application/json',
			'content-disposition': 'attachment; filename="policy.json"',
			'cache-control': 'no-store'
		}
	});
};
