import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const status = params.get('status') ?? '';
	const health = params.get('health') ?? '';
	const client = api(event);
	const [projects, orgs] = await Promise.all([
		client.GET('/api/v1/projects', {
			params: {
				query: {
					q: q || undefined,
					orgId: orgId || undefined,
					status: status || undefined,
					health: health || undefined
				}
			}
		}),
		client.GET('/api/v1/orgs')
	]);
	if (projects.response.status === 404) error(404, 'Projects are turned off.');
	if (!projects.data) error(projects.response.status, 'Could not load projects.');
	const { user } = await event.parent();
	return {
		setup: await modulePacks(event, 'projects'),
		projects: projects.data,
		q,
		orgId,
		status,
		health,
		clients: (orgs.data ?? [])
			.filter((o) => o.kind === 'client')
			.map((o) => ({ value: o.id, label: o.name })),
		canManage: user.grantedPermissions.includes('project:manage')
	};
};

export const actions: Actions = { installModulePack };
