import { error, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Sets one of your UI preferences (`{ value }`), e.g. the ticket page's layout. */
export const PUT: RequestHandler = async (event) => {
	const body: unknown = await event.request.json().catch(() => null);
	if (typeof body !== 'object' || body === null || !('value' in body)) error(400, 'No value.');
	const { response } = await api(event).PUT('/api/v1/me/ui-preferences/{key}', {
		params: { path: { key: event.params.key ?? '' } },
		body: { value: body.value }
	});
	return new Response(null, { status: response.ok ? 204 : response.status });
};

/** Clears one of your UI preferences, back to the default. */
export const DELETE: RequestHandler = async (event) => {
	const { response } = await api(event).DELETE('/api/v1/me/ui-preferences/{key}', {
		params: { path: { key: event.params.key ?? '' } }
	});
	return new Response(null, { status: response.ok ? 204 : response.status });
};
