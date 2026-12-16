import { json, type RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** The dashboard designer's canvas (ADR-134): each cell rendered, or the problem. */
export const POST: RequestHandler = async (event) => {
	const body = await event.request.text();
	const upstream = await fetch(`${apiUrl}/api/v1/dashboards/preview`, {
		method: 'POST',
		headers: { ...apiHeaders(event), 'content-type': 'application/json' },
		body,
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream) return json({ title: 'Could not reach the server.' }, { status: 503 });
	const out: unknown = await upstream.json().catch(() => ({ title: 'Could not show it.' }));
	return json(out, { status: upstream.status });
};
