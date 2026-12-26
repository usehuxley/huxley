import { HUXLEY_API_URL } from '$app/env/private';
import type { RequestHandler } from '@sveltejs/kit';
import { PORTAL_COOKIE } from '#lib/session.ts';

/** A storefront item's image, as the visitor. */
export const GET: RequestHandler = async (event) => {
	const id = encodeURIComponent(event.params.id ?? '');
	const token = event.cookies.get(PORTAL_COOKIE);
	const headers: Record<string, string> = {
		'x-requested-with': 'huxley',
		'x-forwarded-for': event.getClientAddress()
	};
	if (token) headers.cookie = `${PORTAL_COOKIE}=${token}`;
	const upstream = await fetch(`${HUXLEY_API_URL}/api/portal/v1/storefront/items/${id}/image`, {
		headers,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream?.ok || !upstream.body) {
		return new Response(null, { status: upstream?.status ?? 503 });
	}
	return new Response(upstream.body, {
		headers: {
			'content-type': upstream.headers.get('content-type') ?? 'application/octet-stream',
			'x-content-type-options': 'nosniff',
			'cache-control': 'private, max-age=300'
		}
	});
};
