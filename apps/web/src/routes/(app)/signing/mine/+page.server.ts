import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/signing/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/sign/mine');
	if (response.status === 404) error(404, 'Document signing is turned off.');
	return { documents: data ?? [] };
};

export const actions: Actions = {
	/** Opens the signing page (on the portal) with a link just for you. */
	open: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/mine/{recipient}/open', {
			params: { path: { recipient: formString(form, 'recipient') } }
		});
		if (!data) return failed(response.status, e, 'That document isn’t waiting for you any more.');
		// The signing page is on the client portal: another origin, and a
		// form post can't redirect there (CSP form-action 'self'), so the
		// enhanced form navigates itself.
		redirect(303, data.url, { external: [new URL(data.url).origin] });
	}
};
