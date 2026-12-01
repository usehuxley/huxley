import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('kb:write')) error(403, 'You may not write articles.');
	const client = api(event);
	const [templates, orgs] = await Promise.all([
		client.GET('/api/v1/kb/templates'),
		client.GET('/api/v1/orgs')
	]);
	if (templates.response.status === 404) error(404, 'The knowledge base is turned off.');
	if (!templates.data) error(503, 'Could not load the templates.');
	const list = orgs.data ?? [];
	const first = list.find((o) => o.parentId === null)?.id;
	return {
		templates: templates.data,
		canPublish: user.grantedPermissions.includes('kb:publish'),
		orgs: [...list.filter((o) => o.id === first), ...list.filter((o) => o.id !== first)].map(
			(o) => ({ value: o.id, label: o.name })
		)
	};
};

export const actions: Actions = {
	delete: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: problem, response } = await api(event).DELETE('/api/v1/kb/templates/{id}', {
			params: { path: { id } }
		});
		if (response.status !== 204)
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		return { message: 'Template deleted.' };
	},
	starters: async (event) => {
		const orgId = formString(await event.request.formData(), 'orgId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/kb/templates/starters', { body: { orgId } });
		if (!data)
			return fail(response.status, {
				message: problemMessage(problem, 'Could not add the starter templates.')
			});
		return {
			message:
				data.length === 0
					? 'The starter templates are already there.'
					: `Added ${data.length} starter template${data.length === 1 ? '' : 's'}.`
		};
	}
};
