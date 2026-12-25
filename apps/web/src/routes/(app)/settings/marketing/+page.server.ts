import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/marketing/settings');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the marketing settings.');
	return { settings: data };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/settings', {
			body: {
				consentMode: formString(form, 'consentMode') === 'opt_in' ? 'opt_in' : 'opt_out',
				sendRate: Number(formString(form, 'sendRate')) || 60,
				trackOpens: form.has('trackOpens'),
				trackClicks: form.has('trackClicks'),
				footer: formString(form, 'footer'),
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Saved.' };
	}
};
