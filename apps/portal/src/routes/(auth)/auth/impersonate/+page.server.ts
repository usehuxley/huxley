import { fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { adoptSession } from '#lib/server/signin.ts';
import type { Actions, PageServerLoad } from './$types';

// Staff opening the portal as a contact (ADR-144), with the one-time link
// the staff app gave them. As with sign-in links, opening the page doesn't
// use the link; pressing the button does.
export const load: PageServerLoad = ({ url }) => {
	return { token: url.searchParams.get('token') ?? '' };
};

export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const raw = form.get('token');
		const token = typeof raw === 'string' ? raw : '';
		const { response } = await api(event)
			.POST('/api/portal/v1/auth/impersonate', { body: { token } })
			.catch(() => ({ response: null }));
		if (!response || response.status !== 200) {
			return fail(response?.status ?? 503, {
				message:
					response?.status === 401
						? 'This link has been used or has expired. Start again from Huxley.'
						: 'The portal can’t open right now. Try again soon.'
			});
		}
		if (!adoptSession(event.cookies, response.headers.get('set-cookie'))) {
			return fail(502, { message: 'The portal can’t open right now.' });
		}
		redirect(303, '/');
	}
};
