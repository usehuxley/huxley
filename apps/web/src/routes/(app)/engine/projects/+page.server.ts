import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { keyFromName } from '#lib/library/keys.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [projects, orgs, tags] = await Promise.all([
		client.GET('/api/v1/engine-projects', { params: { query: { archived: true } } }),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/tags')
	]);
	if (!projects.data) error(503, 'Could not load the projects.');
	return {
		projects: projects.data,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name })),
		tags: tags.data ?? []
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const orgId = formString(form, 'orgId');
		if (!name || !orgId) {
			return fail(400, { message: 'Give the project a name and an organization.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/engine-projects', {
			body: {
				orgId,
				key: formString(form, 'key').trim() || keyFromName(name),
				name,
				description: formString(form, 'description').trim() || null
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not make the project.')
			});
		}
		redirect(303, `/engine/projects/${data.id}`);
	}
};
