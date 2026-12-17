import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/portal/v1/me/email-preferences');
	if (!data) error(503, 'The portal can’t show this right now.');
	return { preferences: data.items };
};

export const actions: Actions = {
	// Every kind on the page is sent: ticked ones on, the rest off.
	default: async (event) => {
		const form = await event.request.formData();
		const on = new Set(form.getAll('email').filter((v) => typeof v === 'string'));
		const kinds = form.getAll('kind').filter((v): v is string => typeof v === 'string');
		const { data, response } = await api(event).PUT('/api/portal/v1/me/email-preferences', {
			body: { preferences: kinds.map((kind) => ({ kind, email: on.has(kind) })) }
		});
		if (!data) return fail(response.status, { message: 'Your choices couldn’t be saved.' });
		return { saved: true };
	}
};
