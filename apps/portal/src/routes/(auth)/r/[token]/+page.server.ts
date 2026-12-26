import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions, PageServerLoad } from './$types';

// A secret request (sc-325, ADR-148): someone asks the client for a
// password or a file. The answer is encrypted in the browser to the
// request's key before it comes here; this only passes it on.
const PRIVATE = { 'cache-control': 'no-store, private', 'referrer-policy': 'no-referrer' };

export const load: PageServerLoad = async (event) => {
	event.setHeaders(PRIVATE);
	const { data, response } = await api(event)
		.GET('/api/portal/v1/secret-requests/{token}', {
			params: { path: { token: event.params.token } }
		})
		.catch(() => ({ data: undefined, response: undefined }));
	if (!data) {
		if (response?.status === 429) error(429, 'Too many tries. Wait a minute and try again.');
		error(
			404,
			'This request has expired or was already answered. Ask the person who sent it for a new one.'
		);
	}
	return { request: data, token: event.params.token };
};

type Problem = { title?: string; detail?: string; errors?: { message: string }[] } | undefined;

export const actions: Actions = {
	send: async (event) => {
		event.setHeaders(PRIVATE);
		const form = await event.request.formData();
		const ephemeralKey = form.get('ephemeralKey');
		const payload = form.get('payload');
		if (typeof ephemeralKey !== 'string' || typeof payload !== 'string') {
			return fail(400, { message: 'Nothing to send.', gone: false, signIn: false });
		}
		const { error: e, response } = await api(event).POST('/api/portal/v1/secret-requests/{token}', {
			params: { path: { token: event.params.token } },
			body: { ephemeralKey, payload, hasFile: form.get('hasFile') === 'true' }
		});
		if (!response.ok) {
			const p = e as Problem;
			return fail(response.status, {
				message:
					p?.errors?.[0]?.message ??
					([p?.title, p?.detail].filter(Boolean).join('. ') ||
						(response.status === 404
							? 'This request has expired or was already answered.'
							: 'That didn’t work. Try again.')),
				gone: response.status === 404,
				signIn: response.status === 401
			});
		}
		return { sent: true };
	}
};
