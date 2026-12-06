import { json } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { RequestHandler } from './$types';

/** Starts adding a passkey: WebAuthn options for the browser. */
export const POST: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).POST('/api/portal/v1/me/mfa/passkeys/options');
	if (!data) return json(error ?? { message: 'Could not start.' }, { status: response.status });
	return json(data);
};
