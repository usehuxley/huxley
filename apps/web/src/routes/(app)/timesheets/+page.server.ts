import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

const STATUSES = ['submitted', 'approved', 'rejected', 'open'];

export const load: PageServerLoad = async (event) => {
	const asked = event.url.searchParams.get('status') ?? 'submitted';
	const status = STATUSES.includes(asked) ? asked : 'submitted';
	const { data, response } = await api(event).GET('/api/v1/timesheets', {
		params: { query: { status } }
	});
	if (response.status === 404) error(404, 'Timesheets are turned off.');
	if (response.status === 403) error(403, 'You don’t review timesheets.');
	if (!data) error(503, 'Could not load the timesheets.');
	const { user } = await event.parent();
	// Period settings and the payroll export are elsewhere: a pointer to them.
	const manages = user.grantedPermissions.includes('workforce:manage');
	return {
		setup: await modulePacks(event, 'workforce'),
		timesheets: data,
		status,
		manages
	};
};

export const actions: Actions = { installModulePack };
