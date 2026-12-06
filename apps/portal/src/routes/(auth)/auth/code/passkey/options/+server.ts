import { json } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { MFA_COOKIE } from '#lib/session.ts';
import type { RequestHandler } from './$types';

/** Options for answering the sign-in challenge with a passkey. */
export const POST: RequestHandler = async (event) => {
	const challenge = event.cookies.get(MFA_COOKIE) ?? '';
	const { data, response } = await api(event)
		.POST('/api/portal/v1/auth/mfa/passkey', { body: { challenge } })
		.catch(() => ({ data: undefined, response: { status: 503 } }));
	if (!data) {
		return json(
			{ message: 'Sign-in timed out. Start again.', expired: response.status === 401 },
			{ status: response.status }
		);
	}
	return json(data);
};
