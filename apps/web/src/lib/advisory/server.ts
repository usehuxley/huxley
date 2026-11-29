import { error } from '@sveltejs/kit';

type User = { activeModules: string[]; grantedPermissions: string[] };

/** Whether the person may see advisory pages, and what they may change. */
export function advisoryAccess(user: User) {
	const has = (p: string) => user.grantedPermissions.includes(p);
	if (!user.activeModules.includes('advisory')) error(404, 'Advisory is turned off.');
	if (!has('advisory:read') && !has('advisory:manage')) error(403, 'You can’t see advisory work.');
	return { canAdvise: has('advisory:advise'), canManage: has('advisory:manage') };
}
