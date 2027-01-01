import { error } from '@sveltejs/kit';
import { tableQuery } from '#lib/lists/serverTable.ts';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const typeId = params.get('type') ?? '';
	const status = params.get('status') ?? '';
	const orgId = params.get('org') ?? '';
	const warranty = params.get('warranty') ?? '';
	const { sort, page, size } = tableQuery(params);
	const client = api(event);
	const [assets, types, orgs, formats] = await Promise.all([
		client.GET('/api/v1/assets', {
			params: {
				query: {
					q: q || undefined,
					typeId: typeId || undefined,
					status: status || undefined,
					orgId: orgId || undefined,
					inUse: !status,
					warrantyWithinDays: warranty ? Number(warranty) : undefined,
					sort: sort || undefined,
					limit: size,
					offset: (page - 1) * size
				}
			}
		}),
		client.GET('/api/v1/asset-types'),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/asset-labels/formats')
	]);
	if (assets.response.status === 404) error(404, 'Assets are turned off.');
	if (!assets.data) error(503, 'Could not load the assets.');
	const { user } = await event.parent();
	return {
		setup: await modulePacks(event, 'cmdb'),
		q,
		typeId,
		status,
		orgId,
		warranty,
		sort,
		page,
		size,
		total: assets.data.total,
		assets: assets.data.items,
		types: types.data ?? [],
		labelFormats: formats.data ?? [],
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name })),
		canWrite: user.grantedPermissions.includes('asset:write'),
		canConfigure: user.grantedPermissions.includes('cmdb:configure'),
		canDiscover: user.grantedPermissions.includes('discovery:read')
	};
};

export const actions: Actions = { installModulePack };
