import { json } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { adoptSession } from '#lib/server/signin.ts';
import { MFA_COOKIE, MFA_METHODS_COOKIE } from '#lib/session.ts';
import type { RequestHandler } from './$types';

/** Finishes signing in with a passkey's answer to the challenge. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => ({}))) as {
		ceremony?: string;
		credential?: Record<string, never>;
	};
	const challenge = event.cookies.get(MFA_COOKIE) ?? '';
	const { response } = await api(event)
		.POST('/api/portal/v1/auth/mfa', {
			body: {
				challenge,
				passkey: { ceremony: body.ceremony ?? '', credential: body.credential ?? {} }
			}
		})
		.catch(() => ({ response: null }));
	if (!response)
		return json({ message: 'The portal can’t sign you in right now.' }, { status: 503 });
	if (response.status !== 200 || !adoptSession(event.cookies, response.headers.get('set-cookie'))) {
		return json({ message: 'That passkey didn’t work. Try again.' }, { status: 401 });
	}
	event.cookies.delete(MFA_COOKIE, { path: '/auth/code' });
	event.cookies.delete(MFA_METHODS_COOKIE, { path: '/auth/code' });
	return json({ ok: true });
};
