import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import { assignees } from '#lib/tickets/server.ts';
import { campaignBody } from '#lib/marketing/forms.ts';
import { contactIds } from '#lib/marketing/server.ts';
import { MEMBER_STATUSES } from '#lib/marketing/labels.ts';
import type { Actions, PageServerLoad } from './$types';

type MemberStatus = (typeof MEMBER_STATUSES)[number]['value'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const params = event.url.searchParams;
	const status = MEMBER_STATUSES.find((s) => s.value === params.get('status'))?.value;
	const q = params.get('q')?.trim() || undefined;
	const [found, results, members, lists, people, emails] = await Promise.all([
		client.GET('/api/v1/marketing/campaigns/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/marketing/campaigns/{id}/results', { params: { path: { id } } }),
		client.GET('/api/v1/marketing/campaigns/{id}/members', {
			params: { path: { id }, query: { status, q } }
		}),
		client.GET('/api/v1/marketing/lists'),
		assignees(event),
		client.GET('/api/v1/marketing/campaigns/{id}/emails', { params: { path: { id } } })
	]);
	if (found.response.status === 404) error(404, 'Campaign not found.');
	if (!found.data) error(503, 'Could not load the campaign.');
	const { user } = await event.parent();
	return {
		campaign: found.data,
		results: results.data ?? { members: [], sales: null },
		members: members.data ?? [],
		emails: emails.data ?? [],
		status: status ?? '',
		q: q ?? '',
		lists: (lists.data ?? []).map((l) => ({
			value: l.id,
			label: l.kind === 'static' ? `${l.name} (${l.size ?? 0})` : `${l.name} (dynamic)`
		})),
		people: people.people,
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback), errors: fieldErrors(problem) });

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/campaigns/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...campaignBody(form), version: Number(formString(form, 'version')) }
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE(
			'/api/v1/marketing/campaigns/{id}',
			{ params: { path: { id: event.params.id } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, '/marketing/campaigns');
	},
	email: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/campaigns/{id}/emails', {
			params: { path: { id: event.params.id } },
			body: { subject: formString(form, 'subject'), body: '' }
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/marketing/emails/${data.id}`);
	},
	add: async (event) => {
		const form = await event.request.formData();
		const listId = formString(form, 'listId') || null;
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/campaigns/{id}/members', {
			params: { path: { id: event.params.id } },
			body: { contactIds: contactIds(form), listId }
		});
		if (!data) return failed(response.status, problem, 'Could not add them.');
		const already = data.already ? `, ${data.already} already in it` : '';
		return { message: `Added ${data.added}${already}.`, added: true };
	},
	status: async (event) => {
		const form = await event.request.formData();
		const note = formString(form, 'note').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/campaigns/{id}/members/status', {
			params: { path: { id: event.params.id } },
			body: {
				contactIds: contactIds(form),
				status: formString(form, 'status') as MemberStatus,
				note: note || undefined
			}
		});
		if (!data) return failed(response.status, problem, 'Could not change them.');
		return { message: `Changed ${data.changed}.` };
	},
	remove: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/campaigns/{id}/members/remove', {
			params: { path: { id: event.params.id } },
			body: { contactIds: contactIds(form) }
		});
		if (!data) return failed(response.status, problem, 'Could not remove them.');
		return { message: `Removed ${data.changed}.` };
	}
};
