import { HUXLEY_API_URL } from '$app/env/private';
import type { RequestEvent } from '@sveltejs/kit';

/**
 * Streams a signing link's PDF from the API, passing on the visitor's
 * address and browser (they go in the envelope's audit trail).
 */
export async function signingPdf(
	event: RequestEvent,
	file: 'document' | 'final',
	download: boolean
) {
	const token = encodeURIComponent(event.params.token ?? '');
	const headers: Record<string, string> = {
		'x-requested-with': 'huxley',
		'x-forwarded-for': event.getClientAddress(),
		'x-huxley-client-ip': event.getClientAddress()
	};
	const userAgent = event.request.headers.get('user-agent');
	if (userAgent) headers['user-agent'] = userAgent;
	const query = file === 'document' && download ? '?download=true' : '';
	const upstream = await fetch(`${HUXLEY_API_URL}/api/portal/v1/sign/${token}/${file}${query}`, {
		headers,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream?.ok || !upstream.body) {
		return new Response('Could not get the document.', { status: upstream?.status ?? 503 });
	}
	const out = new Headers({ 'cache-control': 'private, no-store' });
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) out.set(name, value);
	}
	return new Response(upstream.body, { headers: out });
}
