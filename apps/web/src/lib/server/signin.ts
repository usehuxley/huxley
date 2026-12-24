import type { Cookies } from '@sveltejs/kit';
import { SESSION_COOKIE, parseSessionCookie } from '#lib/session.ts';

/**
 * Holds the MFA challenge between the password and second-factor steps, with
 * the methods the user can answer it with: `<token>~<method>,<method>`.
 * HttpOnly so page scripts can't read it, and scoped to the login pages.
 */
const MFA_COOKIE = 'hx_mfa';
const MFA_COOKIE_OPTIONS = { path: '/login', httpOnly: true, sameSite: 'strict' } as const;

/**
 * Binds a single sign-on attempt to the browser that started it. `Lax`, not
 * `Strict`: the provider's redirect back is a cross-site navigation, which
 * `Strict` cookies don't accompany.
 */
export const OIDC_COOKIE = 'hx_oidc';
export const OIDC_COOKIE_OPTIONS = {
	path: '/login/oidc',
	httpOnly: true,
	sameSite: 'lax'
} as const;

/**
 * Set by "Sign In Again" (a single sign-on that re-authenticates, ADR-124):
 * the checked path to return to, including when it fails.
 */
export const OIDC_REAUTH_COOKIE = 'hx_oidc_reauth';

/**
 * `path` (an app path) with `name=value` in its query, replacing any value
 * it had: "Sign In Again" returns to a path that already says
 * `sign_in_again=1`, and a failure must not leave that in place.
 */
export function withParam(path: string, name: string, value: string): string {
	const url = new URL(path, 'http://app.invalid');
	url.searchParams.set(name, value);
	return `${url.pathname}${url.search}${url.hash}`;
}

export type MfaMethod = 'passkey' | 'recoveryCode';

export function setChallenge(
	cookies: Cookies,
	challenge: string,
	methods: MfaMethod[],
	expiresAt: string
) {
	const seconds = Math.floor((Date.parse(expiresAt) - Date.now()) / 1000);
	cookies.set(MFA_COOKIE, `${challenge}~${methods.join(',')}`, {
		...MFA_COOKIE_OPTIONS,
		maxAge: Math.max(seconds, 1)
	});
}

export function getChallenge(cookies: Cookies): { token: string; methods: MfaMethod[] } | null {
	const value = cookies.get(MFA_COOKIE);
	if (!value) return null;
	const [token, methods = ''] = value.split('~');
	return { token, methods: methods.split(',').filter(Boolean) as MfaMethod[] };
}

export function clearChallenge(cookies: Cookies) {
	cookies.delete(MFA_COOKIE, MFA_COOKIE_OPTIONS);
}

/**
 * Copies the API's session cookie onto this origin and ends any MFA step.
 * Returns false if the API response carried no session.
 */
export function adoptSession(cookies: Cookies, setCookie: string | null): boolean {
	const session = parseSessionCookie(setCookie);
	if (!session) return false;
	clearChallenge(cookies);
	cookies.set(SESSION_COOKIE, session.token, {
		path: '/',
		httpOnly: true,
		sameSite: 'lax',
		maxAge: session.maxAge
	});
	return true;
}
