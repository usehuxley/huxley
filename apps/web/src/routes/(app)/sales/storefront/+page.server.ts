import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { assignees, fieldErrors } from '#lib/tickets/server.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type ItemInput = components['schemas']['StorefrontItemInput'];
type SettingsInput = components['schemas']['StorefrontSettingsInput'];

const TABS = ['requests', 'items', 'categories', 'settings'] as const;

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const { user } = await event.parent();
	const canConfigure = user.grantedPermissions.includes('sales:configure');
	const [settings, categories, items, requests, products, orgs, people] = await Promise.all([
		client.GET('/api/v1/storefront/settings'),
		client.GET('/api/v1/storefront/categories'),
		client.GET('/api/v1/storefront/items'),
		client.GET('/api/v1/storefront/requests', { params: { query: { limit: 200 } } }),
		canConfigure ? client.GET('/api/v1/catalog/products') : null,
		canConfigure ? client.GET('/api/v1/orgs') : null,
		canConfigure ? assignees(event) : null
	]);
	if (settings.response.status === 404) error(404, 'The storefront is turned off.');
	if (!settings.data || !categories.data || !items.data)
		error(settings.response.status === 403 ? 403 : 503, 'Could not load the storefront.');
	const asked = event.url.searchParams.get('tab') ?? '';
	const tab = (TABS as readonly string[]).includes(asked) ? asked : 'requests';
	return {
		tab,
		canConfigure,
		canWrite: user.grantedPermissions.includes('sales:write'),
		settings: settings.data,
		categories: categories.data,
		items: items.data,
		requests: requests.data ?? [],
		products: (products?.data ?? []).map((p) => ({
			id: p.id,
			sku: p.sku,
			name: p.name,
			active: p.active
		})),
		clients: (orgs?.data ?? [])
			.filter((o) => o.kind === 'client' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name })),
		people: people?.people ?? [],
		setup: await modulePacks(event, 'storefront')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { errors: fieldErrors(problem), message: problemMessage(problem, fallback) });

function parse<T>(form: FormData, name: string): T | null {
	try {
		return JSON.parse(formString(form, name)) as T;
	} catch {
		return null;
	}
}

export const actions: Actions = {
	installModulePack,
	saveSettings: async (event) => {
		const form = await event.request.formData();
		const body = parse<SettingsInput>(form, 'settings');
		if (!body) return fail(400, { errors: {}, message: 'The settings could not be read.' });
		const { error: problem, response } = await api(event).PUT('/api/v1/storefront/settings', {
			body
		});
		if (response.status !== 200) return failed(response.status, problem, 'Could not save them.');
		return { saved: 'Settings saved.' };
	},

	saveCategory: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = {
			name: formString(form, 'name'),
			description: formString(form, 'description'),
			parentId: formString(form, 'parentId') || null
		};
		const { error: problem, response } = id
			? await api(event).PUT('/api/v1/storefront/categories/{id}', {
					params: { path: { id } },
					body
				})
			: await api(event).POST('/api/v1/storefront/categories', { body });
		if (response.status !== 200 && response.status !== 201)
			return failed(response.status, problem, 'Could not save the category.');
		return { saved: id ? 'Category saved.' : 'Category added.' };
	},

	deleteCategory: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/storefront/categories/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (response.status !== 204) return failed(response.status, problem, 'Could not delete it.');
		return { saved: 'Category deleted.' };
	},

	saveItem: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const body = parse<ItemInput>(form, 'item');
		if (!body) return fail(400, { errors: {}, message: 'The item could not be read.' });
		const {
			data,
			error: problem,
			response
		} = id
			? await api(event).PUT('/api/v1/storefront/items/{id}', {
					params: { path: { id } },
					body
				})
			: await api(event).POST('/api/v1/storefront/items', { body });
		if (!data) return failed(response.status, problem, 'Could not save the item.');
		// An image chosen with it goes up once it's saved.
		const file = form.get('image');
		if (file instanceof File && file.size > 0) {
			const upload = new FormData();
			upload.set('file', file, file.name);
			const res = await fetch(
				`${apiUrl}/api/v1/storefront/items/${encodeURIComponent(data.id)}/image`,
				{ method: 'PUT', headers: apiHeaders(event), body: upload }
			).catch(() => null);
			if (res?.status !== 200) {
				const problem: unknown = await res?.json().catch(() => undefined);
				return failed(res?.status ?? 503, problem, 'Saved, but the image could not be kept.');
			}
		} else if (form.get('removeImage') === 'on') {
			await api(event).DELETE('/api/v1/storefront/items/{id}/image', {
				params: { path: { id: data.id } }
			});
		}
		return { saved: id ? 'Item saved.' : 'Item added.' };
	},

	deleteItem: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/storefront/items/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (response.status !== 204) return failed(response.status, problem, 'Could not delete it.');
		return { saved: 'Item deleted.' };
	},

	quote: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/storefront/requests/{id}/quote', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (!data) return failed(response.status, problem, 'Could not draft the quote.');
		redirect(303, `/sales/quotes/${(data as { id: string }).id}`);
	}
};
