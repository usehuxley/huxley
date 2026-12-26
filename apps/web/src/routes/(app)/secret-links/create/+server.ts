import { json, type RequestHandler } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { isApiProblem } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

const NO_STORE = { 'cache-control': 'no-store, private' };

/**
 * Makes a secret link from what the browser encrypted (ADR-148). The key
 * never comes here: the dialog adds it to the URL this returns.
 */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => null)) as
		components['schemas']['NewSecretLink'] | null;
	if (!body) return json({ message: 'Nothing to make a link from.' }, { status: 400 });
	const { data, error, response } = await api(event).POST('/api/v1/secret-links', { body });
	if (!data) {
		const errors: Record<string, string> = {};
		if (isApiProblem(error)) {
			for (const e of error.errors ?? []) {
				const field = e.pointer.split('/').pop();
				if (field) errors[field] = e.message;
			}
		}
		return json(
			{ message: problemMessage(error, 'Could not make the link.'), errors },
			{ status: response.status, headers: NO_STORE }
		);
	}
	return json({ url: data.url, id: data.link.id }, { status: 201, headers: NO_STORE });
};
