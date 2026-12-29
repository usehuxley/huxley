import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { complianceAccess } from '#lib/compliance/server.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const { data, response } = await api(event).GET('/api/v1/grc/overview');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the overview.');
	return { overview: data, setup: await modulePacks(event, 'grc') };
};

export const actions: Actions = { installModulePack };
