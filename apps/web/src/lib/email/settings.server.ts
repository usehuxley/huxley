import { fail, type RequestEvent } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { EmailFormValues } from './form.ts';

type EmailRequest = components['schemas']['EmailSettingsRequest'];

/** The form's fields, without the password or secret, to show again. */
function values(form: FormData): EmailFormValues {
	const security = formString(form, 'security');
	return {
		transport: formString(form, 'transport') === 'graph' ? 'graph' : 'smtp',
		from: formString(form, 'from').trim(),
		host: formString(form, 'host').trim(),
		port: formString(form, 'port').trim(),
		security: security === 'tls' || security === 'none' ? security : 'start_tls',
		username: formString(form, 'username').trim(),
		tenantId: formString(form, 'tenantId').trim(),
		clientId: formString(form, 'clientId').trim(),
		graphUrl: formString(form, 'graphUrl').trim(),
		loginUrl: formString(form, 'loginUrl').trim(),
		testTo: formString(form, 'testTo').trim()
	};
}

/** The API request for the form. A blank password or secret keeps the saved one. */
function request(form: FormData, v: EmailFormValues): EmailRequest {
	const body: EmailRequest = { transport: v.transport, from: v.from };
	if (v.transport === 'smtp') {
		body.smtp = {
			host: v.host,
			port: Number(v.port) || 0,
			security: v.security,
			username: v.username
		};
	} else {
		body.graph = {
			tenantId: v.tenantId,
			clientId: v.clientId,
			url: v.graphUrl || undefined,
			loginUrl: v.loginUrl || undefined
		};
	}
	const secret = formString(form, v.transport === 'graph' ? 'clientSecret' : 'password');
	if (secret) body.secret = secret;
	return body;
}

/** Saves the email settings in the form. */
export async function saveEmail(event: RequestEvent) {
	const form = await event.request.formData();
	const v = values(form);
	const { data, error, response } = await api(event).PUT('/api/v1/platform/email', {
		body: request(form, v)
	});
	if (!data) {
		return fail(response.status, {
			email: { values: v, error: problemMessage(error, 'Could not save the email settings.') }
		});
	}
	return { email: { values: v, saved: true } };
}

/** Sends a test message with the settings in the form, without saving them. */
export async function testEmail(event: RequestEvent) {
	const form = await event.request.formData();
	const v = values(form);
	const { data, error, response } = await api(event).POST('/api/v1/platform/email/test', {
		body: { ...request(form, v), to: v.testTo }
	});
	if (!data) {
		return fail(response.status, {
			email: { values: v, error: problemMessage(error, 'The test email could not be sent.') }
		});
	}
	return { email: { values: v, tested: data.sentTo } };
}

/** Saves the marketing mailer in the form (sc-337); the result is under `mailer`. */
export async function saveMarketingMailer(event: RequestEvent) {
	const form = await event.request.formData();
	const v = values(form);
	const { data, error, response } = await api(event).PUT('/api/v1/marketing/mailer', {
		body: request(form, v)
	});
	if (!data) {
		return fail(response.status, {
			mailer: { values: v, error: problemMessage(error, 'Could not save the marketing mailer.') }
		});
	}
	return { mailer: { values: v, saved: true } };
}

/** Sends a test message with the marketing mailer in the form, without saving it. */
export async function testMarketingMailer(event: RequestEvent) {
	const form = await event.request.formData();
	const v = values(form);
	const { data, error, response } = await api(event).POST('/api/v1/marketing/mailer/test', {
		body: { ...request(form, v), to: v.testTo }
	});
	if (!data) {
		return fail(response.status, {
			mailer: { values: v, error: problemMessage(error, 'The test email could not be sent.') }
		});
	}
	return { mailer: { values: v, tested: data.sentTo } };
}
