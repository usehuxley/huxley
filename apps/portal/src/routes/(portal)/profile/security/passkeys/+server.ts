import { json } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { RequestHandler } from './$types';

/** Finishes adding a passkey with the browser's answer. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => ({}))) as {
		ceremony?: string;
		name?: string;
		credential?: Record<string, never>;
	};
	const { data, error, response } = await api(event).POST('/api/portal/v1/me/mfa/passkeys', {
		body: {
			ceremony: body.ceremony ?? '',
			name: body.name ?? '',
			credential: body.credential ?? {}
		}
	});
	if (!data) {
		return json(error ?? { message: 'Could not add the passkey.' }, { status: response.status });
	}
	return json(data, { status: 201 });
};
