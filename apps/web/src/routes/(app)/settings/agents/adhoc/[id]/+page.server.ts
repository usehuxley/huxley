import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [state, devices] = await Promise.all([
		client.GET('/api/v1/agents/adhoc/{id}', { params: { path: { id: event.params.id } } }),
		client.GET('/api/v1/agents/devices')
	]);
	if (state.response.status === 404) error(404, 'No such ad-hoc run.');
	if (state.response.status === 403) error(403, 'You do not have access to this run.');
	if (!state.data) error(503, 'Could not load the run.');
	const names = new Map((devices.data ?? []).map((d) => [d.id, d.hostname]));
	return {
		state: state.data,
		devices: state.data.run.deviceIds.map((id) => ({ id, hostname: names.get(id) ?? id }))
	};
};

export const actions: Actions = {
	cancel: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/adhoc/{id}/cancel', {
			params: { path: { id: event.params.id } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not cancel it.') });
		}
		return { message: 'Cancelled.' };
	}
};
