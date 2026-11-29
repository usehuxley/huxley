import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { complianceAccess, mapControl, unmapControl } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const client = api(event);
	const [requirement, controls] = await Promise.all([
		client.GET('/api/v1/grc/requirements/{id}', { params: { path: { id: event.params.id } } }),
		canManage ? client.GET('/api/v1/grc/controls') : Promise.resolve({ data: [] })
	]);
	if (!requirement.data)
		error(requirement.response.status === 404 ? 404 : 503, 'No such requirement.');
	const mapped = new Set(requirement.data.controls.map((c) => c.id));
	return {
		requirement: requirement.data,
		controls: (controls.data ?? []).filter((c) => c.active && !mapped.has(c.id)),
		canManage
	};
};

export const actions: Actions = { mapControl, unmapControl };
