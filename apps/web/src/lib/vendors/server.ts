import { error } from '@sveltejs/kit';

type User = { activeModules: string[]; grantedPermissions: string[] };

/** Whether the person may see the vendors directory (ADR-132), and what else they can do there. */
export function vendorsAccess(user: User) {
	const has = (p: string) => user.grantedPermissions.includes(p);
	const on = (m: string) => user.activeModules.includes(m);
	if (!on('inventory') && !on('grc')) error(404, 'Vendors are turned off.');
	if (!has('vendor:read')) error(403, 'You can’t see vendors.');
	return {
		canManage: has('vendor:manage'),
		/** Purchase orders (the inventory module). */
		seeOrders: on('inventory') && has('procurement:read'),
		canOrder: on('inventory') && has('procurement:write'),
		/** Vendor risk (the grc module). */
		seeRisk: on('grc') && has('grc:read'),
		/** Catalog products bought from it (the contracts module). */
		seeProducts: on('contracts') && has('catalog:read'),
		canAssess: on('grc') && has('risk:manage')
	};
}
