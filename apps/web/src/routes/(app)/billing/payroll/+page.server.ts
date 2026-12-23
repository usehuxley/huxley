import { error } from '@sveltejs/kit';
import type { PageServerLoad } from './$types';

/** The payroll export: approved time and time off, for those with workforce:manage. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('workforce')) error(404, 'Timesheets are turned off.');
	if (!user.grantedPermissions.includes('workforce:manage'))
		error(403, 'You can’t export payroll.');
	return {};
};
