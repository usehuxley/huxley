import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { homeOrg } from '#lib/dashboards/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad, RequestEvent } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/links');
	if (!data) error(response.status, 'You can’t see links.');
	const { user } = await event.parent();
	const manage = user.grantedPermissions.includes('link:manage');
	const teams = manage ? ((await api(event).GET('/api/v1/link-teams')).data ?? []) : [];
	return { links: data, manage, teams };
};

/** The link from the add/edit form. */
function linkOf(form: FormData) {
	const optional = (k: string) => formString(form, k) || null;
	return {
		name: formString(form, 'name'),
		url: formString(form, 'url'),
		description: optional('description'),
		category: optional('category'),
		logo: optional('logo'),
		audienceTeams: form.getAll('team').map(String)
	};
}

async function save(event: RequestEvent) {
	const form = await event.request.formData();
	const id = formString(form, 'id');
	const link = linkOf(form);
	if (id) {
		const version = Number(formString(form, 'version')) || undefined;
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/links/{id}', {
			params: { path: { id } },
			body: { ...link, version }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
	} else {
		const orgId = await homeOrg(event);
		if (!orgId) return fail(400, { message: 'You need access to an organization.' });
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/links', {
			body: { orgId, link }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not add it.') });
	}
	return { saved: true };
}

export const actions: Actions = {
	save,
	delete: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { response, error: problem } = await api(event).DELETE('/api/v1/links/{id}', {
			params: { path: { id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		return { deleted: true };
	}
};
