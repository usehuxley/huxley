import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import { standardBody } from './form.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const category = params.get('category') || undefined;
	const inactive = params.get('retired') === 'on';
	const [standards, all, tiers] = await Promise.all([
		client.GET('/api/v1/advisory/standards', { params: { query: { category, inactive } } }),
		client.GET('/api/v1/advisory/standards', { params: { query: { inactive: true } } }),
		client.GET('/api/v1/advisory/tiers')
	]);
	if (!standards.data)
		error(standards.response.status === 403 ? 403 : 503, 'Could not load standards.');
	return {
		standards: standards.data,
		categories: [...new Set((all.data ?? []).map((s) => s.category))].sort(),
		tiers: tiers.data ?? [],
		filters: { category: category ?? '', retired: inactive },
		...access
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/standards', { body: standardBody(form) });
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/advisory/standards/${data.id}`);
	},
	tier: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'tierId');
		const body = {
			name: formString(form, 'name'),
			description: formString(form, 'description') || null,
			position: Number(formString(form, 'position') || '0')
		};
		const client = api(event);
		const { error: problem, response } = id
			? await client.PUT('/api/v1/advisory/tiers/{id}', { params: { path: { id } }, body })
			: await client.POST('/api/v1/advisory/tiers', { body });
		if (!response.ok) return failed(response.status, problem, 'Could not save the tier.');
		return { message: 'Saved.' };
	},
	deleteTier: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/advisory/tiers/{id}', {
			params: { path: { id: formString(form, 'tierId') } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed.' };
	}
};
