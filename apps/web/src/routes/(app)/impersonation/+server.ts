import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { IMPERSONATION_COOKIE, parseImpersonationCookie } from '#lib/session.ts';

/**
 * Starts impersonating (ADR-144) with the passkey's answer and a reason.
 * A staff member: the impersonation cookie is set here, beside the session
 * cookie. A portal contact: the reply's `portalUrl` opens the portal.
 */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as {
		userId?: string;
		portalAccountId?: string;
		reason?: string;
		ceremony?: string;
		credential?: unknown;
	} | null;
	if (!body?.ceremony || !body.credential) {
		return json({ message: 'Invalid request.' }, { status: 400 });
	}
	const { data, error, response } = await api(event).POST('/api/v1/impersonation', {
		body: {
			userId: body.userId ?? null,
			portalAccountId: body.portalAccountId ?? null,
			reason: body.reason ?? '',
			ceremony: body.ceremony,
			// Passed through untouched; the API validates it.
			credential: body.credential as Record<string, never>
		}
	});
	if (!data) {
		return json(
			{ message: problemMessage(error, 'Could not start impersonating.') },
			{ status: response.status }
		);
	}
	if (!data.portalUrl) {
		const cookie = parseImpersonationCookie(response.headers.get('set-cookie'));
		if (!cookie) return json({ message: 'Could not start impersonating.' }, { status: 502 });
		event.cookies.set(IMPERSONATION_COOKIE, cookie.token, {
			path: '/',
			httpOnly: true,
			sameSite: 'lax',
			maxAge: cookie.maxAge
		});
	}
	return json(data, { status: 201, headers: { 'cache-control': 'no-store' } });
};
