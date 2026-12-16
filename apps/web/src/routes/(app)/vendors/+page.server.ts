import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { defaultCurrency } from '#lib/server/currency.ts';
import { failed } from '#lib/compliance/server.ts';
import { vendorsAccess } from '#lib/vendors/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = vendorsAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const clientId = params.get('client') || undefined;
	const all = params.get('all') === 'on';
	const q = params.get('q') ?? '';
	const [vendors, orgs, currency] = await Promise.all([
		client.GET('/api/v1/vendors', { params: { query: { q: q || undefined, all, clientId } } }),
		client.GET('/api/v1/orgs'),
		defaultCurrency(event)
	]);
	if (!vendors.data) error(vendors.response.status === 403 ? 403 : 503, 'Could not load vendors.');
	const list = orgs.data ?? [];
	return {
		vendors: vendors.data,
		providers: list
			.filter((o) => o.kind === 'provider')
			.map((o) => ({ value: o.id, label: o.name })),
		clients: list
			.filter((o) => o.kind === 'client')
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((o) => ({ value: o.id, label: o.name })),
		filters: { clientId: clientId ?? '', all, q },
		defaultCurrency: currency,
		...access
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const opt = (k: string) => formString(form, k).trim() || null;
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/vendors', {
			body: {
				orgId: formString(form, 'orgId'),
				vendor: {
					name: formString(form, 'name'),
					email: opt('email'),
					phone: opt('phone'),
					website: opt('website'),
					currency: formString(form, 'currency') || 'USD'
				}
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add the vendor.');
		redirect(303, `/vendors/${data.id}`);
	}
};
