import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { loadVariables, variableActions } from '#lib/server/variables.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const orgs = (await api(event).GET('/api/v1/orgs')).data ?? [];
	if (orgs.length === 0) error(404, 'No organizations to show variables for.');
	const wanted = event.url.searchParams.get('org');
	const org = orgs.find((o) => o.id === wanted) ?? orgs[0];
	const variables = await loadVariables(event, org.id);
	if (!variables) error(403, 'You do not have access to variables here.');
	return {
		orgs: orgs.map((o) => ({ id: o.id, name: o.name, parentId: o.parentId })),
		org: { id: org.id, name: org.name },
		variables
	};
};

export const actions: Actions = variableActions((_event, form) => formString(form, 'orgId'));
