import { json, type RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** The report designer's preview: SVG pages and the compiled template, or the problem. */
export const POST: RequestHandler = async (event) => {
	const body = await event.request.text();
	const upstream = await fetch(`${apiUrl}/api/v1/reports/preview`, {
		method: 'POST',
		headers: { ...apiHeaders(event), 'content-type': 'application/json' },
		body,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream) return json({ title: 'Could not reach the server.' }, { status: 503 });
	const out: unknown = await upstream.json().catch(() => ({ title: 'Could not render it.' }));
	return json(out, { status: upstream.status });
};
