import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { complianceAccess } from '#lib/compliance/server.ts';
import { mapOrgs } from '#lib/compliance/access-form.ts';
import type { PageServerLoad } from './$types';

/** A compromise of the nodes in `node=` (any number of them), read-only. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const orgs = await mapOrgs(client);
	const orgId = event.url.searchParams.get('org') || orgs[0]?.value;
	if (!orgId) error(404, 'There are no organizations to map.');
	const map = await client.GET('/api/v1/grc/access-map', { params: { query: { orgId } } });
	if (!map.data) error(map.response.status === 404 ? 404 : 503, 'Could not load the access map.');
	const known = new Set(map.data.nodes.map((n) => n.id));
	const chosen = event.url.searchParams
		.getAll('node')
		.filter((id) => known.has(id))
		.slice(0, 50);
	const result =
		chosen.length > 0
			? (
					await client.POST('/api/v1/grc/access-map/simulate', {
						body: { orgId, compromised: chosen }
					})
				).data
			: undefined;
	return {
		orgId,
		orgName: orgs.find((o) => o.value === orgId)?.label ?? 'Organization',
		nodes: map.data.nodes
			.filter((n) => n.status === 'active')
			.map((n) => ({ id: n.id, name: n.name, kind: n.kind, score: n.score.value }))
			.sort((a, b) => a.name.localeCompare(b.name)),
		chosen,
		result
	};
};
