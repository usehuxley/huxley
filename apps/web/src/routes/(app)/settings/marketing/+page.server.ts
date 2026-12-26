import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const [{ data, response }, mailboxes] = await Promise.all([
		api(event).GET('/api/v1/marketing/settings'),
		api(event).GET('/api/v1/mailboxes')
	]);
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the marketing settings.');
	// Mailboxes kept for bounce reports (if the caller may see mailboxes).
	const bounceMailboxes = (mailboxes.data ?? [])
		.filter((m) => m.purpose === 'marketing_bounces')
		.map((m) => ({ value: m.id, label: `${m.name} (${m.address})` }));
	return { settings: data, bounceMailboxes };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/settings', {
			body: {
				consentMode: formString(form, 'consentMode') === 'opt_in' ? 'opt_in' : 'opt_out',
				sendRate: Number(formString(form, 'sendRate')) || 60,
				trackOpens: form.has('trackOpens'),
				trackClicks: form.has('trackClicks'),
				footer: formString(form, 'footer'),
				fromName: formString(form, 'fromName') || null,
				fromAddress: formString(form, 'fromAddress') || null,
				replyTo: formString(form, 'replyTo') || null,
				senderDomains: formString(form, 'senderDomains')
					.split(/[\s,]+/)
					.map((d) => d.trim())
					.filter(Boolean),
				bounceMailboxId: formString(form, 'bounceMailboxId') || null,
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Saved.' };
	}
};
