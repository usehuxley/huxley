import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { homeOrg } from '#lib/dashboards/server.ts';
import { assignTargets, atOrAbove, removeHome, setHome } from '#lib/home/assign.server.ts';
import type { Actions, PageServerLoad } from './$types';

/** Settings → Home Dashboards (sc-263): which dashboard each person's home page shows. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('dashboard:manage')) {
		error(403, 'You can’t manage Home dashboards.');
	}
	const org = await homeOrg(event);
	if (!org) error(404, 'There’s no organization here.');
	const client = api(event);
	const [assigned, dashboards, targets] = await Promise.all([
		client.GET('/api/v1/home-dashboards', { params: { query: { orgId: org } } }),
		client.GET('/api/v1/dashboards', { params: { query: { orgId: org } } }),
		assignTargets(event)
	]);
	if (!assigned.data) error(assigned.response.status, 'You can’t manage Home dashboards here.');
	// Shared dashboards of this organization or above it.
	const above = atOrAbove(targets.allOrgs, org);
	return {
		org,
		assignments: assigned.data,
		dashboards: (dashboards.data ?? [])
			.filter((d) => !d.ownerUserId && d.orgId && above.has(d.orgId))
			.map((d) => ({
				value: d.id,
				label: d.orgId === org ? d.name : `${d.name} (${d.orgName ?? 'above'})`
			})),
		orgs: targets.orgs,
		teams: targets.teams,
		roles: targets.roles,
		people: targets.people
	};
};

export const actions: Actions = {
	setHome,
	removeHome
};
