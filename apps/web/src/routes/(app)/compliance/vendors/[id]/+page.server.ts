import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type Criticality = components['schemas']['GrcVendorCriticality'];
const CRITICALITY: Criticality[] = ['low', 'medium', 'high', 'critical'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const vendor = await client.GET('/api/v1/grc/vendors/{id}', { params: { path: { id } } });
	if (!vendor.data) error(vendor.response.status === 404 ? 404 : 503, 'No such vendor.');
	const [documents, risks] = await Promise.all([
		client.GET('/api/v1/grc/vendors/{id}/documents', { params: { path: { id } } }),
		client.GET('/api/v1/grc/risks', { params: { query: { vendorId: id, closed: true } } })
	]);
	return {
		vendor: vendor.data,
		documents: documents.data ?? [],
		risks: risks.data?.risks ?? [],
		canManage: user.grantedPermissions.includes('risk:manage'),
		me: user.id
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const c = formString(form, 'criticality');
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/vendors/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				orgId: formString(form, 'orgId'),
				name: formString(form, 'name'),
				service: formString(form, 'service') || null,
				website: formString(form, 'website') || null,
				criticality: CRITICALITY.find((x) => x === c) ?? 'medium',
				dataHandled: formString(form, 'dataHandled') || null,
				ownerId: formString(form, 'ownerId') || null,
				status: form.get('offboarded') === 'on' ? 'offboarded' : 'active',
				reviewIntervalDays: Number(formString(form, 'reviewIntervalDays') || '365'),
				notes: formString(form, 'notes') || null
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	review: async (event) => {
		const { error: problem, response } = await api(event).POST('/api/v1/grc/vendors/{id}/review', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Reviewed.' };
	},
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) return fail(400, { message: 'Choose a file.' });
		const body = new FormData();
		for (const k of ['title', 'kind', 'validUntil']) {
			const v = formString(form, k).trim();
			if (v) body.append(k, v);
		}
		body.append('file', file, file.name);
		const res = await fetch(
			`${apiUrl}/api/v1/grc/vendors/${encodeURIComponent(event.params.id)}/documents`,
			{ method: 'POST', headers: apiHeaders(event), body }
		);
		const data: unknown = await res.json().catch(() => null);
		if (!res.ok) return failed(res.status, data, 'Could not keep the file.');
		return { message: 'Kept.' };
	},
	removeDocument: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/grc/vendor-documents/{id}',
			{ params: { path: { id: formString(form, 'documentId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed.' };
	}
};
