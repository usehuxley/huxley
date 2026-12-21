import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type SignInput = components['schemas']['SignInput'];

// The signing page (ADR-136): no sign-in, the link is the key. Opening it
// records that the signer viewed the envelope; everything else is a button.
export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event)
		.GET('/api/portal/v1/sign/{token}', { params: { path: { token: event.params.token } } })
		.catch(() => ({ data: undefined, response: undefined }));
	if (!data) {
		if (response?.status === 429) error(429, 'Too many tries. Wait a minute and try again.');
		error(404, 'This signing link isn’t valid any more. Ask the sender for a new one.');
	}
	return { view: data };
};

type Problem = { detail?: string; errors?: { pointer: string; message: string }[] } | undefined;

function message(e: unknown, fallback: string): string {
	const p = e as Problem;
	return p?.errors?.[0]?.message ?? p?.detail ?? fallback;
}

const path = (token: string) => ({ params: { path: { token } } });

/** A text field of a submitted form ('' for a missing or file one). */
const text = (form: FormData, name: string) => {
	const v = form.get(name);
	return typeof v === 'string' ? v : '';
};

export const actions: Actions = {
	consent: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/portal/v1/sign/{token}/consent', path(event.params.token));
		if (!data)
			return fail(response.status, { message: message(e, 'That didn’t work. Try again.') });
		return { done: 'consent' };
	},
	sendCode: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/portal/v1/sign/{token}/code', path(event.params.token));
		if (!data)
			return fail(response.status, {
				message: message(e, 'The code couldn’t be sent. Try again.')
			});
		return { done: 'code-sent' };
	},
	verifyCode: async (event) => {
		const form = await event.request.formData();
		const code = text(form, 'code').replace(/\s+/g, '');
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/portal/v1/sign/{token}/code/verify', {
			...path(event.params.token),
			body: { code }
		});
		if (!data)
			return fail(response.status, {
				message: message(e, 'That code isn’t right.'),
				codeSent: true
			});
		return { done: 'verified' };
	},
	sign: async (event) => {
		const form = await event.request.formData();
		let body: SignInput;
		try {
			body = JSON.parse(text(form, 'payload') || '{}') as SignInput;
		} catch {
			return fail(400, { message: 'That didn’t work. Try again.' });
		}
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/portal/v1/sign/{token}/sign', {
			...path(event.params.token),
			body
		});
		if (!data)
			return fail(response.status, { message: message(e, 'That didn’t work. Try again.') });
		return { done: 'signed', completed: data.completed };
	},
	decline: async (event) => {
		const form = await event.request.formData();
		const reason = text(form, 'reason').trim();
		if (!reason) return fail(422, { message: 'Say why you’re declining.', declining: true });
		const { error: e, response } = await api(event).POST('/api/portal/v1/sign/{token}/decline', {
			...path(event.params.token),
			body: { reason }
		});
		if (!response.ok)
			return fail(response.status, { message: message(e, 'That didn’t work. Try again.') });
		return { done: 'declined' };
	}
};
