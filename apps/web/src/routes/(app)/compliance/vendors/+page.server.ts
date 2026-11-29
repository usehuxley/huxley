import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type Criticality = components['schemas']['GrcVendorCriticality'];
const CRITICALITY: Criticality[] = ['low', 'medium', 'high', 'critical'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const orgId = params.get('org') || undefined;
	const offboarded = params.get('offboarded') === 'on';
	const [vendors, orgs] = await Promise.all([
		client.GET('/api/v1/grc/vendors', { params: { query: { orgId, offboarded } } }),
		client.GET('/api/v1/orgs')
	]);
	if (!vendors.data) error(vendors.response.status === 403 ? 403 : 503, 'Could not load vendors.');
	const all = orgs.data ?? [];
	return {
		vendors: vendors.data,
		orgs: [
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` })),
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name }))
		],
		filters: { orgId: orgId ?? '', offboarded },
		canManage: user.grantedPermissions.includes('risk:manage')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const c = formString(form, 'criticality');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/vendors', {
			body: {
				orgId: formString(form, 'orgId'),
				name: formString(form, 'name'),
				service: formString(form, 'service') || null,
				website: formString(form, 'website') || null,
				criticality: CRITICALITY.find((x) => x === c) ?? 'medium'
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/compliance/vendors/${data.id}`);
	}
};
