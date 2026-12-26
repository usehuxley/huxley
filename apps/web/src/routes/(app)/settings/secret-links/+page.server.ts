import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/secret-links/settings');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the secret link settings.');
	return { settings: data };
};

const num = (form: FormData, name: string) => Number(formString(form, name).trim() || '0');

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: e,
			response
		} = await api(event).PUT('/api/v1/secret-links/settings', {
			body: {
				defaultViews: num(form, 'defaultViews'),
				maxViews: num(form, 'maxViews'),
				defaultHours: num(form, 'defaultHours'),
				maxDays: num(form, 'maxDays'),
				allowFiles: form.has('allowFiles'),
				maxFileKb: num(form, 'maxFileKb'),
				retrievalStep: form.has('retrievalStep'),
				keepReceivedDays: num(form, 'keepReceivedDays')
			}
		});
		if (!data)
			return fail(response.status, { message: problemMessage(e, 'Could not save the settings.') });
		return { message: 'Saved.' };
	}
};
