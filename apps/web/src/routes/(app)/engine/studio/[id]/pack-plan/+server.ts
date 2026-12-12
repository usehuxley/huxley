import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * What a pack made from the project would hold, and the name of its
 * organization (`?orgId=`), to suggest the pack's owner.
 */
export const GET: RequestHandler = async (event) => {
	const client = api(event);
	const { data, response } = await client.POST('/api/v1/engine-projects/{id}/pack-plan', {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!data) return json(null, { status: response.status });
	const orgId = event.url.searchParams.get('orgId');
	const org = orgId
		? (await client.GET('/api/v1/orgs/{id}', { params: { path: { id: orgId } } })).data
		: undefined;
	return json({ plan: data, orgName: org?.name ?? null });
};
