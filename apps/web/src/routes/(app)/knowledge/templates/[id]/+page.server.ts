import { error, fail, redirect } from '@sveltejs/kit';
import { templateFields } from '#lib/kb/form.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('kb:publish')) error(403, 'You may not keep templates.');
	const client = api(event);
	const [template, categories] = await Promise.all([
		client.GET('/api/v1/kb/templates/{id}', { params: { path: { id: event.params.id } } }),
		client.GET('/api/v1/kb/categories')
	]);
	if (!template.data) error(template.response.status === 403 ? 403 : 404, 'No such template.');
	return {
		template: template.data,
		categories: (categories.data ?? []).map((c) => ({ value: c.id, label: c.name }))
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/kb/templates/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...templateFields(form), version: Number(form.get('version')) }
		});
		if (response.status !== 200) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not save the template.')
			});
		}
		redirect(303, '/knowledge/templates');
	}
};
