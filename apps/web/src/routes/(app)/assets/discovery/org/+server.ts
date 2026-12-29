import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * What the profile editor needs about one organization (`org`): its sites,
 * its agent devices as collectors (best first), whether discovery is turned
 * on for it, and the SNMP credentials its profiles can use.
 */
export const GET: RequestHandler = async (event) => {
	const org = event.url.searchParams.get('org') ?? '';
	if (!/^[0-9a-f-]{36}$/i.test(org))
		return json({ sites: [], collectors: [], settings: null, snmp: [] });
	const client = api(event);
	const [sites, collectors, settings, snmp] = await Promise.all([
		client.GET('/api/v1/orgs/{id}/sites', { params: { path: { id: org } } }),
		client.GET('/api/v1/discovery/collectors', { params: { query: { orgId: org } } }),
		client.GET('/api/v1/discovery/settings/{org_id}', { params: { path: { org_id: org } } }),
		client.GET('/api/v1/discovery/snmp-credentials', { params: { query: { orgId: org } } })
	]);
	return json(
		{
			sites: (sites.data ?? []).map((s) => ({ value: s.id, label: s.name })),
			collectors: collectors.data ?? [],
			settings: settings.data ?? null,
			// SNMP vault items the profile can use: never their secrets.
			snmp: (snmp.data ?? []).map((i) => ({
				id: i.id,
				name: i.name,
				orgName: i.orgName,
				version: i.snmp?.version ?? ''
			}))
		},
		{ headers: { 'cache-control': 'private, no-store' } }
	);
};
