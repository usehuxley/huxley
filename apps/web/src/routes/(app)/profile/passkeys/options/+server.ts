import { json, type RequestHandler } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/**
 * Starts adding a passkey: re-checks the password (or, with none, that the
 * session is a recent single sign-on) and returns WebAuthn options. A
 * failure names the `field` at fault, e.g. `password`.
 */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as { password?: string } | null;
	const { data, error, response } = await api(event).POST('/api/v1/auth/passkeys/options', {
		body: { password: body?.password ?? '' }
	});
	if (!data) {
		const field = isApiProblem(error) ? error.errors?.[0]?.pointer.replace(/^\//, '') : undefined;
		// `sign-in-too-old`: a single sign-on more than 5 minutes ago. The
		// page offers "Sign In Again".
		const reason = isApiProblem(error) ? error.type.split('/problems/')[1] : undefined;
		return json(
			{ message: problemMessage(error, 'Could not start adding a passkey.'), field, reason },
			{ status: response.status }
		);
	}
	return json(data, { headers: { 'cache-control': 'no-store' } });
};
