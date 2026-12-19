import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') || undefined;
	const [list, templates, orgs] = await Promise.all([
		client.GET('/api/v1/grc/policies', { params: { query: { orgId, q: q || undefined } } }),
		client.GET('/api/v1/grc/policy-templates'),
		client.GET('/api/v1/orgs')
	]);
	if (!list.data) error(list.response.status === 403 ? 403 : 503, 'Could not load policies.');
	const all = orgs.data ?? [];
	return {
		policies: list.data,
		templates: templates.data ?? [],
		orgs: [
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name })),
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` }))
		],
		q,
		orgId: orgId ?? '',
		canAssess: user.grantedPermissions.includes('grc:assess')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const template = formString(form, 'template');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/policies', {
			body: {
				orgId: formString(form, 'orgId'),
				title: formString(form, 'title'),
				category: formString(form, 'category') || null,
				template: template || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/compliance/policies/${data.id}`);
	}
};
