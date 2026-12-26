import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import { MEMBER_STATUSES } from '#lib/marketing/labels.ts';
import type { Actions, PageServerLoad } from './$types';

type MemberStatus = (typeof MEMBER_STATUSES)[number]['value'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const found = await client.GET('/api/v1/marketing/emails/{id}', { params: { path: { id } } });
	if (found.response.status === 404) error(404, 'Email not found.');
	if (!found.data) error(503, 'Could not load the email.');
	const email = found.data;
	const [campaign, preview, recipients] = await Promise.all([
		client.GET('/api/v1/marketing/campaigns/{id}', {
			params: { path: { id: email.campaignId } }
		}),
		client.GET('/api/v1/marketing/emails/{id}/preview', { params: { path: { id } } }),
		email.status === 'draft'
			? Promise.resolve({ data: [] })
			: client.GET('/api/v1/marketing/emails/{id}/recipients', { params: { path: { id } } })
	]);
	const { user } = await event.parent();
	return {
		email,
		campaign: campaign.data ?? null,
		preview: preview.data ?? null,
		recipients: recipients.data ?? [],
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback), errors: fieldErrors(problem) });

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const statuses = form
			.getAll('statuses')
			.filter((s): s is string => typeof s === 'string')
			.filter((s): s is MemberStatus => MEMBER_STATUSES.some((m) => m.value === s));
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/emails/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				subject: formString(form, 'subject'),
				body: formString(form, 'body'),
				statuses,
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	test: async (event) => {
		const form = await event.request.formData();
		const to = formString(form, 'to').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/emails/{id}/test', {
			params: { path: { id: event.params.id } },
			body: { to: to || null }
		});
		if (!data) return failed(response.status, problem, 'Could not send the test.');
		return { message: `Test sent to ${data.to}.` };
	},
	schedule: async (event) => {
		const form = await event.request.formData();
		const when = formString(form, 'at');
		// The browser's local time, as it was typed, with its offset.
		const offset = formString(form, 'offset');
		const at = when ? new Date(`${when}:00${offset || 'Z'}`).toISOString() : null;
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/emails/{id}/schedule', {
			params: { path: { id: event.params.id } },
			body: { at }
		});
		if (!data) return failed(response.status, problem, 'Could not send it.');
		return { message: at ? 'Scheduled.' : 'Sending now.' };
	},
	cancel: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/emails/{id}/cancel', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not cancel it.');
		return { message: 'Cancelled.' };
	},
	delete: async (event) => {
		const found = await api(event).GET('/api/v1/marketing/emails/{id}', {
			params: { path: { id: event.params.id } }
		});
		const { response, error: problem } = await api(event).DELETE('/api/v1/marketing/emails/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(
			303,
			found.data ? `/marketing/campaigns/${found.data.campaignId}` : '/marketing/campaigns'
		);
	}
};
