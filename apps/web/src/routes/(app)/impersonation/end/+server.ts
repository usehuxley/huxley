import { redirect, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { IMPERSONATION_COOKIE } from '#lib/session.ts';

/** Ends the impersonation (ADR-144): back to your own session. */
export const POST: RequestHandler = async (event) => {
	try {
		await api(event).POST('/api/v1/impersonation/end', { signal: AbortSignal.timeout(5000) });
	} catch {
		// The cookie goes regardless; the impersonation expires on its own.
	}
	event.cookies.delete(IMPERSONATION_COOKIE, { path: '/' });
	redirect(303, '/');
};
