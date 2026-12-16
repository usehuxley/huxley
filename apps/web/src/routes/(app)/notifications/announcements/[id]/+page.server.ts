import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	// Reading it marks the reader's notification read.
	event.depends('app:notifications');
	const { data, response } = await api(event).GET('/api/v1/announcements/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(response.status, 'Notification not found.');
	let names: [string, string][] = [];
	if (data.canManage) {
		const o = (await api(event).GET('/api/v1/announcements/options')).data;
		if (o) names = [...o.teams, ...o.roles, ...o.users, ...o.clients].map((x) => [x.id, x.name]);
	}
	return { announcement: data, names };
};

export const actions: Actions = {
	expire: async (event) => {
		const { response, error: problem } = await api(event).POST(
			'/api/v1/announcements/{id}/expire',
			{ params: { path: { id: event.params.id } } }
		);
		if (!response.ok)
			return fail(response.status, { message: problemMessage(problem, 'Could not end it.') });
		return { ended: true };
	}
};
