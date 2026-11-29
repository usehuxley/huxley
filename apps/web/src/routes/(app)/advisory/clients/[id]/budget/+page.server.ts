import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { PageServerLoad, Actions } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const id = event.params.id;
	const years = Math.min(5, Math.max(1, Number(event.url.searchParams.get('years') ?? '3') || 3));
	const scenario = event.url.searchParams.get('scenario') === 'minimum' ? 'minimum' : 'recommended';
	const [profile, budget, items, lifecycle] = await Promise.all([
		client.GET('/api/v1/advisory/clients/{id}/profile', { params: { path: { id } } }),
		client.GET('/api/v1/advisory/clients/{id}/budget', {
			params: { path: { id }, query: { years } }
		}),
		client.GET('/api/v1/advisory/clients/{id}/budget-items', { params: { path: { id } } }),
		client.GET('/api/v1/advisory/clients/{id}/lifecycle', {
			params: { path: { id }, query: { years } }
		})
	]);
	if (!profile.data || !budget.data)
		error(profile.response.status === 404 ? 404 : 503, 'No such client.');
	return {
		profile: profile.data,
		budget: budget.data,
		items: items.data ?? [],
		lifecycle: lifecycle.data ?? [],
		years,
		scenario,
		...access
	};
};

export const actions: Actions = {
	addItem: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/clients/{id}/budget-items',
			{
				params: { path: { id: event.params.id } },
				body: {
					category: formString(form, 'category'),
					title: formString(form, 'title'),
					quarter: formString(form, 'quarter'),
					oneTimeCost: formString(form, 'oneTimeCost') || null,
					recurringCost: formString(form, 'recurringCost') || null,
					scenario: form.get('recommendedOnly') === 'on' ? 'recommended' : 'minimum'
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added.' };
	},
	deleteItem: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/advisory/budget-items/{id}',
			{ params: { path: { id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed.' };
	},
	replacements: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/clients/{id}/lifecycle/recommend', {
			params: {
				path: { id: event.params.id },
				query: { years: Number(formString(form, 'years') || '3') }
			}
		});
		if (!data) return failed(response.status, problem, 'Could not draft them.');
		return {
			message: data.drafted === 0 ? 'Nothing new to draft.' : `Drafted ${data.drafted} on the plan.`
		};
	}
};
