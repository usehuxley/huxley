import type { RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** The program's plan of action and milestones, as CSV. */
export const GET: RequestHandler = async (event) => {
	const id = encodeURIComponent(event.params.id ?? '');
	const closed = event.url.searchParams.get('closed') === 'true';
	const upstream = await fetch(`${apiUrl}/api/v1/grc/programs/${id}/poam.csv?closed=${closed}`, {
		headers: apiHeaders(event),
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream?.ok || !upstream.body) {
		return new Response('Not available.', { status: upstream?.status ?? 503 });
	}
	const headers = new Headers({ 'x-content-type-options': 'nosniff' });
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) headers.set(name, value);
	}
	return new Response(upstream.body, { headers });
};
