import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { complianceAccess } from '#lib/compliance/server.ts';
import { picklistActions } from '#lib/picklists/server.ts';
import type { Actions, PageServerLoad } from './$types';

/** The Risk Categories list, kept by those with grc:manage. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	if (!canManage) error(403, 'You can’t keep the risk categories.');
	const { data, response } = await api(event).GET('/api/v1/picklists/{list}', {
		params: { path: { list: 'risk-categories' } }
	});
	if (response.status === 404) error(404, 'Compliance is turned off.');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the risk categories.');
	return { categories: data };
};

export const actions: Actions = picklistActions(['risk-categories']);
