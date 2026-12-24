import { redirect, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { safeNext } from '#lib/session.ts';
import {
	OIDC_COOKIE,
	OIDC_COOKIE_OPTIONS,
	OIDC_REAUTH_COOKIE,
	withParam
} from '#lib/server/signin.ts';

/**
 * Starts single sign-on: asks the API for the provider's authorization URL,
 * binds the sign-in to this browser with a cookie, and redirects there.
 *
 * A GET link rather than a form: the CSP's `form-action 'self'` would block a
 * form submission that redirects to the provider.
 *
 * `?reauth=1` is "Sign In Again" (ADR-124): the provider must ask for the
 * user's sign-in again, so a passkey can be added without a password. If
 * that fails, the callback returns to `next` with `?sign_in_again=failed`
 * rather than the sign-in page, as the user is still signed in.
 */
export const GET: RequestHandler = async (event) => {
	const next = safeNext(event.url.searchParams.get('next'));
	const reauthenticate = event.url.searchParams.get('reauth') === '1';
	const { data } = await api(event)
		.POST('/api/v1/auth/oidc/start', {
			body: { provider: event.params.key ?? '', next, reauthenticate },
			signal: AbortSignal.timeout(10000)
		})
		.catch(() => ({ data: undefined }));
	if (!data) {
		redirect(
			303,
			reauthenticate ? withParam(next, 'sign_in_again', 'failed') : '/login?sso_error=unavailable'
		);
	}
	event.cookies.set(OIDC_COOKIE, data.state, { ...OIDC_COOKIE_OPTIONS, maxAge: 600 });
	if (reauthenticate) {
		event.cookies.set(OIDC_REAUTH_COOKIE, next, { ...OIDC_COOKIE_OPTIONS, maxAge: 600 });
	} else {
		event.cookies.delete(OIDC_REAUTH_COOKIE, OIDC_COOKIE_OPTIONS);
	}
	// SvelteKit's redirect() refuses other origins on purpose; sending the
	// browser to the identity provider is the one place we mean to.
	return new Response(null, {
		status: 303,
		headers: { location: data.authorizationUrl, 'cache-control': 'no-store' }
	});
};
