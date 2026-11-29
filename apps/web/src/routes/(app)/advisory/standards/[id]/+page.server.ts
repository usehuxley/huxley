import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import { standardBody } from '../form.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const [standard, tiers] = await Promise.all([
		client.GET('/api/v1/advisory/standards/{id}', { params: { path: { id: event.params.id } } }),
		client.GET('/api/v1/advisory/tiers')
	]);
	if (!standard.data) error(standard.response.status === 404 ? 404 : 503, 'No such standard.');
	return { standard: standard.data, tiers: tiers.data ?? [], ...access };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const client = api(event);
		const current = await client.GET('/api/v1/advisory/standards/{id}', {
			params: { path: { id: event.params.id } }
		});
		const { error: problem, response } = await client.PUT('/api/v1/advisory/standards/{id}', {
			params: { path: { id: event.params.id } },
			body: standardBody(form, current.data?.key ?? '')
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	}
};
