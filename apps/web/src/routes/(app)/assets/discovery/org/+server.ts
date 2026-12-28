import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * What the profile editor needs about one organization (`org`): its sites,
 * its agent devices as collectors (best first), and whether discovery is
 * turned on for it.
 */
export const GET: RequestHandler = async (event) => {
	const org = event.url.searchParams.get('org') ?? '';
	if (!/^[0-9a-f-]{36}$/i.test(org)) return json({ sites: [], collectors: [], settings: null });
	const client = api(event);
	const [sites, collectors, settings] = await Promise.all([
		client.GET('/api/v1/orgs/{id}/sites', { params: { path: { id: org } } }),
		client.GET('/api/v1/discovery/collectors', { params: { query: { orgId: org } } }),
		client.GET('/api/v1/discovery/settings/{org_id}', { params: { path: { org_id: org } } })
	]);
	return json(
		{
			sites: (sites.data ?? []).map((s) => ({ value: s.id, label: s.name })),
			collectors: collectors.data ?? [],
			settings: settings.data ?? null
		},
		{ headers: { 'cache-control': 'private, no-store' } }
	);
};
