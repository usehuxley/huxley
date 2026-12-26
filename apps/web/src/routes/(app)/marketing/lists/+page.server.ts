import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [lists, orgs] = await Promise.all([
		client.GET('/api/v1/marketing/lists'),
		client.GET('/api/v1/orgs')
	]);
	if (lists.response.status === 404) error(404, 'Marketing is turned off.');
	if (!lists.data) error(503, 'Could not load lists.');
	const { user } = await event.parent();
	return {
		lists: lists.data,
		providers: (orgs.data ?? [])
			.filter((o) => o.kind === 'provider' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name })),
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/lists', {
			body: {
				orgId: formString(form, 'orgId'),
				list: {
					name: formString(form, 'name'),
					description: formString(form, 'description'),
					kind: formString(form, 'kind') === 'dynamic' ? 'dynamic' : 'static'
				}
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not add the list.'),
				errors: fieldErrors(problem)
			});
		}
		redirect(303, `/marketing/lists/${data.id}`);
	}
};
