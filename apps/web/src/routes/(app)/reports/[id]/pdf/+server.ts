import type { RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** The report's published version as a PDF, with its parameters' defaults. */
export const GET: RequestHandler = async (event) => {
	const id = encodeURIComponent(event.params.id ?? '');
	const upstream = await fetch(`${apiUrl}/api/v1/reports/${id}/render`, {
		method: 'POST',
		headers: { ...apiHeaders(event), 'content-type': 'application/json' },
		body: JSON.stringify({}),
		signal: event.request.signal
	}).catch(() => null);
	if (!upstream?.ok || !upstream.body) {
		const problem = (await upstream?.json().catch(() => null)) as { detail?: string } | null;
		return new Response(problem?.detail ?? 'Could not render the report.', {
			status: upstream?.status ?? 503
		});
	}
	const headers = new Headers({ 'x-content-type-options': 'nosniff' });
	for (const name of ['content-type', 'content-disposition']) {
		const value = upstream.headers.get(name);
		if (value) headers.set(name, value);
	}
	return new Response(upstream.body, { headers });
};
