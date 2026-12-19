import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const status = (['open', 'fulfilled', 'closed', 'cancelled'] as const).find(
		(s) => s === params.get('status')
	);
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const client = api(event);
	const [list, orgs] = await Promise.all([
		client.GET('/api/v1/sales-orders', {
			params: { query: { status, q: q || undefined, orgId: orgId || undefined } }
		}),
		client.GET('/api/v1/orgs')
	]);
	if (list.response.status === 404) error(404, 'Sales is turned off.');
	if (!list.data) error(503, 'Could not load orders.');
	return {
		orders: list.data,
		status: status ?? '',
		q,
		orgId,
		clients: (orgs.data ?? [])
			.filter((o) => o.kind === 'client')
			.map((o) => ({ value: o.id, label: o.name }))
	};
};
