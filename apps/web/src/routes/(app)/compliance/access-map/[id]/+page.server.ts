import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import { edgeBody, nodeBody } from '#lib/compliance/access-form.ts';
import { scopeList } from '#lib/compliance/access.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const detail = await client.GET('/api/v1/grc/access-nodes/{id}', { params: { path: { id } } });
	if (!detail.data) error(detail.response.status === 404 ? 404 : 503, 'No such node.');
	const orgId = detail.data.node.orgId;
	const [vendors, matrices] = await Promise.all([
		client.GET('/api/v1/grc/vendors', { params: { query: { orgId } } }),
		client.GET('/api/v1/grc/risk-matrices')
	]);
	return {
		detail: detail.data,
		vendors: (vendors.data ?? []).map((v) => ({ value: v.id, label: v.name })),
		matrices: matrices.data ?? [],
		canManage: user.grantedPermissions.includes('risk:manage'),
		me: user.id
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/grc/access-nodes/{id}', {
			params: { path: { id: event.params.id } },
			body: nodeBody(form)
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	delete: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/access-nodes/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, `/compliance/access-map?org=${formString(form, 'orgId')}`);
	},
	addEdge: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/access-edges', {
			body: edgeBody(form)
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Edge added.' };
	},
	updateEdge: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/grc/access-edges/{id}', {
			params: { path: { id: formString(form, 'edgeId') } },
			body: edgeBody(form)
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Edge saved.' };
	},
	addRisk: async (event) => {
		const form = await event.request.formData();
		const vendorId = formString(form, 'vendorId');
		const assetId = formString(form, 'assetId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/risks', {
			body: {
				orgId: formString(form, 'orgId'),
				title: formString(form, 'title'),
				description: formString(form, 'description') || null,
				matrixId: formString(form, 'matrixId') || null,
				inherentLikelihood: Number(formString(form, 'likelihood')),
				inherentImpact: Number(formString(form, 'impact')),
				vendorId: vendorId || null,
				assetIds: assetId ? [assetId] : [],
				source: 'access_map',
				sourceRef: event.params.id
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Risk added.' };
	},
	addDelegation: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/access-nodes/{id}/delegation-clients', {
			params: { path: { id: event.params.id } },
			body: {
				clientId: formString(form, 'clientId'),
				name: name || null,
				scopes: scopeList(formString(form, 'scopes'))
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Delegation client added.' };
	},
	removeEdge: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/access-edges/{id}', {
			params: { path: { id: formString(form, 'edgeId') } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Edge removed.' };
	}
};
