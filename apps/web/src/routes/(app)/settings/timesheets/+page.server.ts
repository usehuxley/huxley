import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

/** How timesheet periods are cut: those with workforce:manage set it. */
export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/timesheets/settings');
	if (response.status === 404) error(404, 'Timesheets are turned off.');
	if (response.status === 403) error(403, 'You can’t change timesheet settings.');
	if (!data) error(503, 'Could not load the timesheet settings.');
	return { settings: data };
};

export const actions: Actions = {
	settings: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/timesheets/settings', {
			body: {
				periodDays: Number(formString(form, 'periodDays')) || 7,
				anchor: formString(form, 'anchor')
			}
		});
		if (response.status !== 200) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save them.') });
		}
		return { done: 'Timesheet settings saved.' };
	}
};
