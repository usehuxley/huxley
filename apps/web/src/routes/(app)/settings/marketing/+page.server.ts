import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { saveMarketingMailer, testMarketingMailer } from '#lib/email/settings.server.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [{ data, response }, mailboxes, mailer, me, plus] = await Promise.all([
		client.GET('/api/v1/marketing/settings'),
		client.GET('/api/v1/mailboxes'),
		client.GET('/api/v1/marketing/mailer'),
		client.GET('/api/v1/auth/me'),
		client.GET('/api/v1/marketing/settings/plus-check')
	]);
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the marketing settings.');
	// Mailboxes kept for bounce reports (if the caller may see mailboxes).
	const bounceMailboxes = (mailboxes.data ?? [])
		.filter((m) => m.purpose === 'marketing_bounces')
		.map((m) => ({ value: m.id, label: `${m.name} (${m.address})` }));
	return {
		settings: data,
		bounceMailboxes,
		// Only people who set up marketing see its mailer.
		mailer: mailer.data ?? null,
		email: me.data?.email ?? '',
		// The latest plus-addressing check, if one was sent (sc-376).
		plusCheck: plus.data ?? null
	};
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
	},
	/** Looks up the saved From domain's SPF, DKIM and DMARC records (sc-337). */
	dns: async (event) => {
		const form = await event.request.formData();
		const selector = formString(form, 'dkimSelector').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/settings/dns-check', {
			body: { dkimSelector: selector || null }
		});
		if (!data) {
			return fail(response.status, {
				dns: { selector, error: problemMessage(problem, 'Could not check the DNS records.') }
			});
		}
		return { dns: { selector, check: data } };
	},
	/** Sends a probe to the bounce mailbox's plus address (sc-376). */
	plusCheck: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/settings/plus-check');
		if (!data) {
			return fail(response.status, {
				plus: { error: problemMessage(problem, 'Could not send the check.') }
			});
		}
		return { plus: { sent: true } };
	},
	mailerSave: saveMarketingMailer,
	mailerTest: testMarketingMailer,
	mailerRemove: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/marketing/mailer');
		if (!response.ok && response.status !== 404) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not remove the marketing mailer.')
			});
		}
		return { mailerRemoved: true };
	}
};
