import type { RequestHandler } from '@sveltejs/kit';
import { apiHeaders, apiUrl } from '#lib/server/api.ts';

/** The program's Statement of Applicability for one framework, as CSV. */
export const GET: RequestHandler = async (event) => {
	const id = encodeURIComponent(event.params.id ?? '');
	const version = encodeURIComponent(event.url.searchParams.get('versionId') ?? '');
	const upstream = await fetch(
		`${apiUrl}/api/v1/grc/programs/${id}/statement-of-applicability?versionId=${version}`,
		{ headers: apiHeaders(event), signal: event.request.signal }
	).catch(() => null);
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
