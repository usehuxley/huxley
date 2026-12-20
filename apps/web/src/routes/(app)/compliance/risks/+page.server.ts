import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type RiskStatus = components['schemas']['RiskStatus'];
const STATUSES: RiskStatus[] = ['identified', 'treating', 'accepted', 'closed'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') || undefined;
	const status = STATUSES.find((s) => s === params.get('status'));
	const overAppetite = params.get('over') === 'on';
	const vendorId = params.get('vendor') || undefined;
	const [risks, matrices, orgs, vendors] = await Promise.all([
		client.GET('/api/v1/grc/risks', {
			params: { query: { orgId, status, overAppetite, vendorId, q: q || undefined } }
		}),
		client.GET('/api/v1/grc/risk-matrices'),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/grc/vendors')
	]);
	if (!risks.data) error(risks.response.status === 403 ? 403 : 503, 'Could not load risks.');
	const all = orgs.data ?? [];
	return {
		risks: risks.data.risks,
		heatMap: risks.data.heatMap,
		matrices: matrices.data ?? [],
		orgs: [
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name })),
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` }))
		],
		vendors: (vendors.data ?? []).map((v) => ({ value: v.id, label: v.name, orgId: v.orgId })),
		filters: {
			q,
			orgId: orgId ?? '',
			status: status ?? '',
			overAppetite,
			vendorId: vendorId ?? ''
		},
		canManage: user.grantedPermissions.includes('risk:manage'),
		/** May keep the Risk Categories list. */
		canManageCategories: user.grantedPermissions.includes('grc:manage')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/risks', {
			body: {
				orgId: formString(form, 'orgId'),
				title: formString(form, 'title'),
				description: formString(form, 'description') || null,
				vendorId: formString(form, 'vendorId') || null,
				matrixId: formString(form, 'matrixId') || null,
				inherentLikelihood: Number(formString(form, 'likelihood')),
				inherentImpact: Number(formString(form, 'impact'))
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/compliance/risks/${data.id}`);
	}
};
