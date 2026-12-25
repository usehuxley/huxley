import { HUXLEY_API_URL } from '$app/env/private';
import type { RequestEvent } from '@sveltejs/kit';
import { createHuxleyClient } from '@usehuxley/api-client';
import { IMPERSONATION_COOKIE, SESSION_COOKIE } from '#lib/session.ts';

type ApiEvent = Pick<RequestEvent, 'fetch' | 'cookies' | 'getClientAddress' | 'request'>;

/**
 * Server-side API client acting for the current browser request.
 *
 * Forwards the session cookie (and the impersonation cookie, while
 * impersonating), the client's address (the API trusts it only
 * when `HUXLEY_HTTP__TRUST_FORWARDED_FOR` is set), the user agent for audit
 * records, and the anti-forgery header the API requires on state changes.
 */
export function api(event: ApiEvent) {
	return createHuxleyClient(HUXLEY_API_URL, { fetch: event.fetch, headers: apiHeaders(event) });
}

/** The headers `api()` sends, for calls that bypass the typed client (streams). */
export function apiHeaders(event: ApiEvent): Record<string, string> {
	const headers: Record<string, string> = {
		'x-requested-with': 'huxley',
		'x-forwarded-for': event.getClientAddress(),
		// The same, for deployments where the API reads it from a header a
		// router sets (HUXLEY_HTTP__CLIENT_IP_HEADER; the Azure template).
		'x-huxley-client-ip': event.getClientAddress()
	};
	const token = event.cookies.get(SESSION_COOKIE);
	if (token) {
		headers.cookie = `${SESSION_COOKIE}=${token}`;
		// Impersonating someone (ADR-144): the API acts as them.
		const impersonation = event.cookies.get(IMPERSONATION_COOKIE);
		if (impersonation) headers.cookie += `; ${IMPERSONATION_COOKIE}=${impersonation}`;
	}
	const userAgent = event.request.headers.get('user-agent');
	if (userAgent) headers['user-agent'] = userAgent;
	return headers;
}

/** The API's base URL. */
export const apiUrl = HUXLEY_API_URL;
