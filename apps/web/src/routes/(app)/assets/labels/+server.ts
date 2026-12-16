import type { RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** Asset tag labels as a PDF: passes the print dialog's choices to the API. */
export const POST: RequestHandler = async (event) => {
	const body = await event.request.text();
	const upstream = await fetch(`${apiUrl}/api/v1/asset-labels`, {
		method: 'POST',
		headers: { ...apiHeaders(event), 'content-type': 'application/json' },
		body,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream) return new Response('Could not make the labels.', { status: 503 });
	if (!upstream.ok || !upstream.body) {
		// The problem (JSON) as it is, so the dialog can say what's wrong.
		return new Response(await upstream.text(), {
			status: upstream.status,
			headers: { 'content-type': upstream.headers.get('content-type') ?? 'text/plain' }
		});
	}
	const headers = new Headers();
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) headers.set(name, value);
	}
	return new Response(upstream.body, { headers });
};
