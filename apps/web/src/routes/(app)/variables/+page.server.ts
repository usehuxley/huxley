import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { variableActions } from '#lib/server/variables.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	if (orgs.length === 0) error(404, 'No organizations to show variables for.');
	const wanted = event.url.searchParams.get('org');
	const ids = new Set(orgs.map((o) => o.id));
	const org =
		orgs.find((o) => o.id === wanted) ??
		orgs.find((o) => !o.parentId || !ids.has(o.parentId)) ??
		orgs[0];
	const { data: overview } = await client.GET('/api/v1/orgs/{id}/variables/overview', {
		params: { path: { id: org.id } }
	});
	if (!overview) error(403, 'You do not have access to variables here.');
	return {
		orgs: orgs.map((o) => ({ id: o.id, name: o.name, parentId: o.parentId ?? null })),
		org: { id: org.id, name: org.name, parentId: org.parentId ?? null },
		overview
	};
};

export const actions: Actions = variableActions((_event, form) => formString(form, 'orgId'));
