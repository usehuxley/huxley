import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const status = (['draft', 'sent', 'accepted', 'declined'] as const).find(
		(s) => s === params.get('status')
	);
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const client = api(event);
	const [list, orgs] = await Promise.all([
		client.GET('/api/v1/quotes', {
			params: { query: { status, q: q || undefined, orgId: orgId || undefined } }
		}),
		client.GET('/api/v1/orgs')
	]);
	if (list.response.status === 404) error(404, 'Sales is turned off.');
	if (!list.data) error(503, 'Could not load quotes.');
	const { user } = await event.parent();
	return {
		quotes: list.data,
		status: status ?? '',
		q,
		orgId,
		clients: (orgs.data ?? [])
			.filter((o) => o.kind === 'client')
			.map((o) => ({ value: o.id, label: o.name })),
		canWrite: user.grantedPermissions.includes('sales:write'),
		setup: await modulePacks(event, 'sales')
	};
};

export const actions: Actions = { installModulePack };
