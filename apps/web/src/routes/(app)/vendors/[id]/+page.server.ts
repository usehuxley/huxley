import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { defaultCurrency } from '#lib/server/currency.ts';
import { failed } from '#lib/compliance/server.ts';
import { vendorsAccess } from '#lib/vendors/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type Criticality = components['schemas']['GrcVendorCriticality'];
const CRITICALITY: Criticality[] = ['low', 'medium', 'high', 'critical'];
const TABS = ['overview', 'orders', 'products', 'clients', 'risk'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = vendorsAccess(user);
	const client = api(event);
	const id = event.params.id;
	const params = event.url.searchParams;
	const vendor = await client.GET('/api/v1/vendors/{id}', { params: { path: { id } } });
	if (!vendor.data) error(vendor.response.status === 404 ? 404 : 503, 'No such vendor.');
	const [orders, products, clients, assessments, orgs, currency] = await Promise.all([
		access.seeOrders
			? client.GET('/api/v1/purchase-orders', { params: { query: { vendorId: id } } })
			: null,
		access.seeProducts
			? client.GET('/api/v1/catalog/products', { params: { query: { vendorId: id } } })
			: null,
		client.GET('/api/v1/vendors/{id}/clients', { params: { path: { id } } }),
		access.seeRisk
			? client.GET('/api/v1/grc/vendors', { params: { query: { vendorId: id, offboarded: true } } })
			: null,
		client.GET('/api/v1/orgs'),
		defaultCurrency(event)
	]);
	const assessed = assessments?.data ?? [];
	// The assessment shown on the Risk tab: the organization asked for, or the first.
	const org = params.get('org');
	const assessment = assessed.find((a) => a.orgId === org) ?? assessed[0] ?? null;
	const [documents, risks] = assessment
		? await Promise.all([
				client.GET('/api/v1/grc/vendors/{id}/documents', {
					params: { path: { id: assessment.id } }
				}),
				client.GET('/api/v1/grc/risks', {
					params: { query: { vendorId: assessment.id, closed: true } }
				})
			])
		: [null, null];
	const using = new Set((clients.data ?? []).map((c) => c.orgId));
	const all = orgs.data ?? [];
	const tab = params.get('tab') ?? 'overview';
	const orgName = new Map(all.map((o) => [o.id, o.name]));
	return {
		vendor: vendor.data,
		orders: orders?.data ?? [],
		// Catalog products bought from it, that you can see: whose they are
		// unless they're the vendor's provider's own.
		products: (products?.data ?? []).map((p) => ({
			id: p.id,
			sku: p.sku,
			name: p.name,
			kind: p.kind,
			active: p.active,
			currency: p.currency,
			cost: p.cost ?? null,
			price: p.price ?? null,
			org: p.orgId === vendor.data.orgId ? null : (orgName.get(p.orgId) ?? null)
		})),
		clients: clients.data ?? [],
		assessments: assessed,
		assessment,
		documents: documents?.data ?? [],
		risks: risks?.data?.risks ?? [],
		// Clients that could be marked as using it.
		addable: all
			.filter((o) => o.kind === 'client' && !using.has(o.id))
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((o) => ({ value: o.id, label: o.name })),
		// Organizations that could assess it: its provider, or a client.
		assessable: all
			.filter(
				(o) =>
					!assessed.some((a) => a.orgId === o.id) &&
					(o.id === vendor.data.orgId || o.kind === 'client')
			)
			.sort((a, b) =>
				a.id === vendor.data.orgId
					? -1
					: b.id === vendor.data.orgId
						? 1
						: a.name.localeCompare(b.name)
			)
			.map((o) => ({
				value: o.id,
				label: o.id === vendor.data.orgId ? `${o.name} (your MSP)` : o.name
			})),
		tab: TABS.includes(tab) ? tab : 'overview',
		me: user.id,
		defaultCurrency: currency,
		...access
	};
};

const riskBody = (form: FormData) => {
	const c = formString(form, 'criticality');
	return {
		orgId: formString(form, 'orgId'),
		service: formString(form, 'service') || null,
		criticality: CRITICALITY.find((x) => x === c) ?? 'medium',
		dataHandled: formString(form, 'dataHandled') || null,
		ownerId: formString(form, 'ownerId') || null,
		status: form.get('offboarded') === 'on' ? ('offboarded' as const) : ('active' as const),
		reviewIntervalDays: Number(formString(form, 'reviewIntervalDays') || '365'),
		notes: formString(form, 'notes') || null
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const opt = (k: string) => formString(form, k).trim() || null;
		const { error: problem, response } = await api(event).PUT('/api/v1/vendors/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				accountNumber: opt('accountNumber'),
				email: opt('email'),
				phone: opt('phone'),
				website: opt('website'),
				address: opt('address'),
				currency: formString(form, 'currency') || 'USD',
				paymentTerms: opt('paymentTerms'),
				notes: opt('notes'),
				active: form.get('active') === 'on'
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	remove: async (event) => {
		const { error: problem, response } = await api(event).DELETE('/api/v1/vendors/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		redirect(303, '/vendors');
	},
	addClient: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/vendors/{id}/clients', {
			params: { path: { id: event.params.id } },
			body: { orgId: formString(form, 'orgId') }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added.' };
	},
	removeClient: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/vendors/{id}/clients/{org_id}',
			{ params: { path: { id: event.params.id, org_id: formString(form, 'orgId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed.' };
	},
	assess: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/vendors', {
			body: { ...riskBody(form), vendorId: event.params.id, status: null }
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/vendors/${event.params.id}?tab=risk&org=${data.orgId}`);
	},
	saveRisk: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/vendors/{id}', {
			params: { path: { id: formString(form, 'assessmentId') } },
			body: riskBody(form)
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	review: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/grc/vendors/{id}/review', {
			params: { path: { id: formString(form, 'assessmentId') } }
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
		const assessment = encodeURIComponent(formString(form, 'assessmentId'));
		const res = await fetch(`${apiUrl}/api/v1/grc/vendors/${assessment}/documents`, {
			method: 'POST',
			headers: apiHeaders(event),
			body
		});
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
