import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed, uploadPdf } from '#lib/signing/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/sign/settings');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the signing settings.');
	return { settings: data };
};

const days = (form: FormData, name: string) => {
	const v = formString(form, name).trim();
	return v ? Number(v) : null;
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: e,
			response
		} = await api(event).PUT('/api/v1/sign/settings', {
			body: {
				tsaUrl: formString(form, 'tsaUrl').trim() || null,
				reminderDays: days(form, 'reminderDays'),
				expiryDays: days(form, 'expiryDays') ?? 30,
				requireCode: form.has('requireCode'),
				quoteSignature: form.has('quoteSignature'),
				consentText: formString(form, 'consentText').trim()
			}
		});
		if (!data) return failed(response.status, e, 'Could not save the settings.');
		return { message: 'Saved.' };
	},
	generate: async (event) => {
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/settings/seal/generate');
		if (!data) return failed(response.status, e, 'Could not make a certificate.');
		return { message: 'A new sealing certificate is in use.' };
	},
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) {
			return fail(400, { message: 'Choose a .p12 or .pfx file.' });
		}
		const res = await uploadPdf(event, '/api/v1/sign/settings/seal/upload', file, {
			password: formString(form, 'password')
		});
		if (!res.ok) return failed(res.status, res.json, 'Could not use that certificate.');
		return { message: 'Your certificate is in use.' };
	}
};
