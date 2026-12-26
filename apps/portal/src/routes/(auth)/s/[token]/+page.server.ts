import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

// A secret link (ADR-148). Nothing but the link's own state is loaded; the
// key stays in the address's #fragment, which browsers never send here.
const PRIVATE = { 'cache-control': 'no-store, private', 'referrer-policy': 'no-referrer' };

export const load: PageServerLoad = async (event) => {
	event.setHeaders(PRIVATE);
	const { data, response } = await api(event)
		.GET('/api/portal/v1/secret-links/{token}', {
			params: { path: { token: event.params.token } }
		})
		.catch(() => ({ data: undefined, response: undefined }));
	if (!data) {
		if (response?.status === 429) error(429, 'Too many tries. Wait a minute and try again.');
		error(
			404,
			'This link has expired or was already used. Ask the person who sent it for a new one.'
		);
	}
	return { link: data, token: event.params.token };
};

type Problem = { title?: string; detail?: string; errors?: { message: string }[] } | undefined;

export const actions: Actions = {
	open: async (event) => {
		event.setHeaders(PRIVATE);
		const form = await event.request.formData();
		const passphrase = form.get('passphrase');
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/portal/v1/secret-links/{token}/open', {
			params: { path: { token: event.params.token } },
			body: { passphrase: typeof passphrase === 'string' && passphrase ? passphrase : null }
		});
		if (!data) {
			const p = e as Problem;
			return fail(response.status, {
				message:
					p?.errors?.[0]?.message ??
					([p?.title, p?.detail].filter(Boolean).join('. ') || null) ??
					(response.status === 404
						? 'This link has expired or was already used.'
						: 'That didn’t work. Try again.'),
				gone: response.status === 404,
				signIn: response.status === 401
			});
		}
		return { payload: data.payload, viewsLeft: data.viewsLeft };
	}
};
