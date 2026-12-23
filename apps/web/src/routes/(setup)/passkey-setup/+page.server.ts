import { error, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { SESSION_COOKIE, safeNext } from '#lib/session.ts';
import type { PageServerLoad } from './$types';

/**
 * The passkey setup wizard (ADR-124, sc-242): a staff member who must add a
 * passkey lands here, outside the app shell, until they have one. The app
 * layout sends every other page here, and the API refuses everything but
 * profile and passkey calls, so this and signing out are all that's left.
 * Once a passkey is added it carries on to `next`.
 */
export const load: PageServerLoad = async (event) => {
	const next = safeNext(event.url.searchParams.get('next'));
	const client = api(event);
	const me = await client.GET('/api/v1/auth/me');
	if (me.response.status === 401) {
		event.cookies.delete(SESSION_COOKIE, { path: '/' });
		redirect(303, `/login?next=${encodeURIComponent(next)}`);
	}
	if (!me.data) error(503, 'The Huxley API is unavailable. Try again shortly.');
	// A new instance's first owner adds theirs in the first-run wizard.
	if (me.data.setupRequired) redirect(303, '/setup');
	if (!me.data.mfaSetupRequired) redirect(303, next);
	const methods = await client.GET('/api/v1/auth/methods');
	return {
		next,
		user: me.data,
		passkeysEnabled: methods.data?.passkeys ?? false
	};
};
