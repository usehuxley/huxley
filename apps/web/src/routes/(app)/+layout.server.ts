import { error, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { ORG_COOKIE } from '#lib/orgContext.ts';
import { IMPERSONATION_COOKIE, SESSION_COOKIE } from '#lib/session.ts';
import type { LayoutServerLoad } from './$types';

/** Every page in the app requires a signed-in user. */
export const load: LayoutServerLoad = async (event) => {
	let result;
	try {
		result = await api(event).GET('/api/v1/auth/me', { signal: AbortSignal.timeout(5000) });
	} catch {
		error(503, 'The Huxley API is unavailable. Try again shortly.');
	}

	if (result.response.status === 401 && event.cookies.get(IMPERSONATION_COOKIE)) {
		// The impersonation ended (or expired): back to the administrator's
		// own session (ADR-144).
		event.cookies.delete(IMPERSONATION_COOKIE, { path: '/' });
		redirect(303, '/?impersonation=ended');
	}
	if (result.response.status === 401) {
		event.cookies.delete(SESSION_COOKIE, { path: '/' });
		const next = event.url.pathname + event.url.search;
		redirect(303, next === '/' ? '/login' : `/login?next=${encodeURIComponent(next)}`);
	}
	if (!result.data) {
		error(503, 'The Huxley API is unavailable. Try again shortly.');
	}
	// A new instance's first owner sets it up (ADR-119), starting with a
	// passkey; anyone else needing a passkey (ADR-124) gets the passkey setup
	// wizard, outside the app, as the API refuses everything else until they
	// have one. It returns them here afterwards.
	if (result.data.setupRequired) {
		redirect(303, '/setup');
	} else if (result.data.mfaSetupRequired) {
		const next = event.url.pathname + event.url.search;
		redirect(
			303,
			next === '/' ? '/passkey-setup' : `/passkey-setup?next=${encodeURIComponent(next)}`
		);
	}
	event.depends('app:notifications');
	const unread = await api(event)
		.GET('/api/v1/notifications/unread-count')
		.then((r) => r.data?.unreadCount ?? 0)
		.catch(() => 0);
	// The old organization switcher's cookie: no longer used.
	if (event.cookies.get(ORG_COOKIE)) event.cookies.delete(ORG_COOKIE, { path: '/' });
	return { user: result.data, unreadNotifications: unread };
};
