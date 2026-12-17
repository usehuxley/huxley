import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

// The manage link in portal emails: no sign-in, the link is the key (for
// one contact and one kind of email). Opening it changes nothing, so mail
// scanners that follow links can't unsubscribe anyone; the buttons do.
export const load: PageServerLoad = async (event) => {
	const { data } = await api(event)
		.GET('/api/portal/v1/email-preferences/{token}', {
			params: { path: { token: event.params.token } }
		})
		.catch(() => ({ data: undefined }));
	if (!data) error(404, 'This link isn’t valid, or it has expired.');
	return { link: data };
};

const choose = (email: boolean) =>
	(async (event) => {
		const { data, response } = await api(event).PUT('/api/portal/v1/email-preferences/{token}', {
			params: { path: { token: event.params.token } },
			body: { email }
		});
		if (!data) return fail(response.status, { message: 'That didn’t work. Try again.' });
		return { email: data.preference.email };
	}) satisfies Actions[string];

export const actions: Actions = {
	unsubscribe: choose(false),
	resubscribe: choose(true)
};
