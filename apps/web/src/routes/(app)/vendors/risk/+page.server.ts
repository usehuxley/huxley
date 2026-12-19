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
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') || undefined;
	const offboarded = params.get('offboarded') === 'on';
	const canRead = user.grantedPermissions.includes('vendor:read');
	const [assessments, orgs, directory] = await Promise.all([
		client.GET('/api/v1/grc/vendors', {
			params: { query: { orgId, offboarded, q: q || undefined } }
		}),
		client.GET('/api/v1/orgs'),
		canRead ? client.GET('/api/v1/vendors') : null
	]);
	if (!assessments.data) {
		error(assessments.response.status === 403 ? 403 : 503, 'Could not load vendor risk.');
	}
	const all = orgs.data ?? [];
	return {
		assessments: assessments.data,
		orgs: [
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` })),
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name }))
		],
		directory: (directory?.data ?? []).map((v) => ({ value: v.id, label: v.name })),
		filters: { q, orgId: orgId ?? '', offboarded },
		canManage: user.grantedPermissions.includes('risk:manage')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const c = formString(form, 'criticality');
		const vendorId = formString(form, 'vendorId');
		const orgId = formString(form, 'orgId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/vendors', {
			body: {
				orgId,
				...(vendorId
					? { vendorId }
					: { name: formString(form, 'name'), website: formString(form, 'website') || null }),
				service: formString(form, 'service') || null,
				criticality: CRITICALITY.find((x) => x === c) ?? 'medium'
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/vendors/${data.vendorId}?tab=risk&org=${data.orgId}`);
	}
};
