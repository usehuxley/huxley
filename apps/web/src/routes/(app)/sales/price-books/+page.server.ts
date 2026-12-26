import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type PriceBookInput = components['schemas']['PriceBookInput'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const { user } = await event.parent();
	const canConfigure = user.grantedPermissions.includes('sales:configure');
	const [books, products, orgs] = await Promise.all([
		client.GET('/api/v1/price-books'),
		client.GET('/api/v1/catalog/products'),
		canConfigure ? client.GET('/api/v1/orgs') : null
	]);
	if (books.response.status === 404) error(404, 'Sales is turned off.');
	if (!books.data) error(books.response.status === 403 ? 403 : 503, 'Could not load price books.');
	// Each book's own prices, for editing.
	const full = await Promise.all(
		books.data.map(async (b) => {
			const { data } = await client.GET('/api/v1/price-books/{id}', {
				params: { path: { id: b.id } }
			});
			return data ?? b;
		})
	);
	return {
		canConfigure,
		books: full,
		products: (products.data ?? []).map((p) => ({
			id: p.id,
			sku: p.sku,
			name: p.name,
			price: p.price ?? null,
			currency: p.currency,
			active: p.active
		})),
		clients: (orgs?.data ?? [])
			.filter((o) => o.kind === 'client' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name }))
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { errors: fieldErrors(problem), message: problemMessage(problem, fallback) });

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		let body: PriceBookInput;
		try {
			body = JSON.parse(formString(form, 'book')) as PriceBookInput;
		} catch {
			return fail(400, { errors: {}, message: 'The price book could not be read.' });
		}
		const { error: problem, response } = id
			? await api(event).PUT('/api/v1/price-books/{id}', { params: { path: { id } }, body })
			: await api(event).POST('/api/v1/price-books', { body });
		if (response.status !== 200 && response.status !== 201)
			return failed(response.status, problem, 'Could not save the price book.');
		return { saved: id ? 'Price book saved.' : 'Price book added.' };
	},

	delete: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/price-books/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (response.status !== 204) return failed(response.status, problem, 'Could not delete it.');
		return { saved: 'Price book deleted.' };
	}
};
