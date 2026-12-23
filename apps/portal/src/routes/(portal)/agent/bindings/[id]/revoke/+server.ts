import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Revokes a secret binding for the company's devices. */
export const POST: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).POST(
		'/api/portal/v1/agents/bindings/{id}/revoke',
		{ params: { path: { id: event.params.id ?? '' } } }
	);
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not revoke it.' }, { status: response.status });
	}
	return json(data);
};
