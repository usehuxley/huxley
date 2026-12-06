import { redirect, type Cookies } from '@sveltejs/kit';
import { MFA_COOKIE, MFA_METHODS_COOKIE, PORTAL_COOKIE, parsePortalCookie } from '#lib/session.ts';

/** Sets the portal session from the API's `Set-Cookie`. Whether it did. */
export function adoptSession(cookies: Cookies, setCookie: string | null): boolean {
	const session = parsePortalCookie(setCookie);
	if (!session) return false;
	cookies.set(PORTAL_COOKIE, session.token, {
		path: '/',
		httpOnly: true,
		sameSite: 'lax',
		maxAge: session.maxAge
	});
	return true;
}

/**
 * A sign-in answered 202: a second factor is needed. Keeps the challenge
 * (and what it accepts) in cookies and goes to the code page.
 */
export function toCodeStep(cookies: Cookies, body: unknown, next: string) {
	const reply = body as { challenge?: unknown; methods?: unknown } | undefined;
	const challenge = reply?.challenge;
	if (typeof challenge !== 'string') return;
	const options = { path: '/auth/code', httpOnly: true, sameSite: 'strict', maxAge: 300 } as const;
	cookies.set(MFA_COOKIE, challenge, options);
	const methods = Array.isArray(reply?.methods)
		? reply.methods.filter((m): m is string => typeof m === 'string')
		: [];
	cookies.set(MFA_METHODS_COOKIE, methods.join(','), options);
	redirect(303, `/auth/code?next=${encodeURIComponent(next)}`);
}
