import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** Every agreement you can see, across organizations; search and status from the address. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('contracts')) error(404, 'Agreements are turned off.');
	if (!user.grantedPermissions.includes('agreement:read')) error(403, 'You can’t see agreements.');
	const client = api(event);
	const params = event.url.searchParams;
	const q = (params.get('q') ?? '').trim();
	const status = params.get('status') ?? '';
	const [agreements, orgs] = await Promise.all([
		client.GET('/api/v1/agreements'),
		client.GET('/api/v1/orgs')
	]);
	if (!agreements.data)
		error(agreements.response.status === 403 ? 403 : 503, 'Could not load agreements.');
	const providers = new Set(
		(orgs.data ?? []).filter((o) => o.kind === 'provider').map((o) => o.id)
	);
	const words = q.toLowerCase();
	const shown = agreements.data.filter(
		(a) =>
			(status === 'all' ? true : status ? a.status === status : a.status !== 'cancelled') &&
			(!words || a.name.toLowerCase().includes(words) || a.orgName.toLowerCase().includes(words))
	);
	return {
		agreements: shown.map((a) => ({
			id: a.id,
			name: a.name,
			kind: a.kind,
			status: a.status,
			orgId: a.orgId,
			orgName: a.orgName,
			provider: providers.has(a.orgId),
			startsOn: a.startsOn,
			endsOn: a.endsOn ?? null,
			autoRenew: a.autoRenew
		})),
		total: agreements.data.length,
		filters: { q, status }
	};
};
