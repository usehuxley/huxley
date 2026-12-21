import { error, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

/** Documents sent to you for signature, and ones you signed lately. */
export const load: PageServerLoad = async (event) => {
	const { data } = await api(event)
		.GET('/api/portal/v1/sign/mine')
		.catch(() => ({ data: undefined }));
	return { documents: data ?? [] };
};

export const actions: Actions = {
	/** Opens the signing page with a short-lived link for you. */
	open: async (event) => {
		const form = await event.request.formData();
		const recipient = form.get('recipient');
		if (typeof recipient !== 'string') error(400, 'Choose a document.');
		const { data } = await api(event).POST('/api/portal/v1/sign/mine/{recipient}/open', {
			params: { path: { recipient } }
		});
		if (!data) error(404, 'That document isn’t waiting for you any more.');
		redirect(303, `/sign/${encodeURIComponent(data.token)}`);
	}
};
