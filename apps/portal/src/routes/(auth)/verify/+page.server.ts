import { fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { Actions } from './$types';

// Verify (ADR-136): is this file a document signed and sealed here,
// unchanged? The browser works out the file's SHA-256; only that is sent.
export const actions: Actions = {
	default: async (event) => {
		const form = await event.request.formData();
		const sha256 = form.get('sha256');
		const name = form.get('name');
		if (typeof sha256 !== 'string' || !/^[0-9a-f]{64}$/i.test(sha256)) {
			return fail(422, { message: 'Choose a PDF to check.' });
		}
		const { data, response } = await api(event).POST('/api/portal/v1/sign/verify', {
			body: { sha256 }
		});
		if (!data) {
			return fail(response.status, {
				message:
					response.status === 429
						? 'Too many checks. Wait a minute and try again.'
						: 'That didn’t work. Try again.'
			});
		}
		return { result: data, name: typeof name === 'string' ? name : '', sha256 };
	}
};
