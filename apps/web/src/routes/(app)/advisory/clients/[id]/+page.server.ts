import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type AlignmentStatus = components['schemas']['AlignmentStatus'];
type Role = components['schemas']['StakeholderRole'];
const STATUSES: AlignmentStatus[] = ['aligned', 'misaligned', 'not_applicable', 'not_reviewed'];
const ROLES: Role[] = ['decision_maker', 'finance', 'technical', 'champion', 'other'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const id = event.params.id;
	const profile = await client.GET('/api/v1/advisory/clients/{id}/profile', {
		params: { path: { id } }
	});
	if (!profile.data) error(profile.response.status === 404 ? 404 : 503, 'No such client.');
	const [alignment, tiers, contacts, reviews, users, business, templates] = await Promise.all([
		client.GET('/api/v1/advisory/clients/{id}/alignment', { params: { path: { id } } }),
		client.GET('/api/v1/advisory/tiers'),
		user.activeModules.includes('crm') && user.grantedPermissions.includes('crm:read')
			? client.GET('/api/v1/orgs/{id}/contacts', { params: { path: { id } } })
			: Promise.resolve({ data: undefined }),
		client.GET('/api/v1/advisory/alignment-reviews', { params: { query: { orgId: id } } }),
		client.GET('/api/v1/users', { params: { query: { limit: 200 } } }),
		client.GET('/api/v1/advisory/business-reviews', { params: { query: { orgId: id } } }),
		client.GET('/api/v1/advisory/review-templates')
	]);
	const people = (users.data?.items ?? [])
		.filter((u) => u.status === 'active' && u.kind === 'human')
		.map((u) => ({ value: u.id, label: u.displayName }));
	return {
		profile: profile.data,
		alignment: alignment.data ?? {
			score: { score: null, categories: [], trend: [] },
			standards: []
		},
		tiers: (tiers.data ?? []).map((t) => ({ value: t.id, label: t.name })),
		contacts: (contacts.data?.items ?? []).map((c) => ({
			value: c.id,
			label: `${c.firstName} ${c.lastName}`.trim() || (c.email ?? 'Contact')
		})),
		reviews: reviews.data ?? [],
		businessReviews: (business.data ?? []).slice(0, 8),
		templates: (templates.data ?? [])
			.filter((t) => t.active)
			.map((t) => ({ value: t.id, label: t.name })),
		people,
		me: { id: user.id, name: user.displayName },
		// The advisors come from the account team, kept on the client's page.
		canSeeTeam: user.activeModules.includes('crm') && user.grantedPermissions.includes('crm:read'),
		...access
	};
};

export const actions: Actions = {
	profile: async (event) => {
		const form = await event.request.formData();
		const opt = (k: string) => formString(form, k) || null;
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/clients/{id}/profile',
			{
				params: { path: { id: event.params.id } },
				body: {
					tierId: opt('tierId'),
					goals: opt('goals'),
					priorities: opt('priorities'),
					notes: opt('notes')
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	stakeholder: async (event) => {
		const form = await event.request.formData();
		const r = formString(form, 'role');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/clients/{id}/stakeholders',
			{
				params: { path: { id: event.params.id } },
				body: {
					contactId: formString(form, 'contactId'),
					role: ROLES.find((x) => x === r) ?? 'other',
					notes: formString(form, 'notes') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not add them.');
		return { message: 'Added.' };
	},
	removeStakeholder: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/advisory/stakeholders/{id}',
			{ params: { path: { id: formString(form, 'stakeholderId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not remove them.');
		return { message: 'Removed.' };
	},
	align: async (event) => {
		const form = await event.request.formData();
		const s = formString(form, 'status');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/clients/{id}/alignment/{standard_id}',
			{
				params: { path: { id: event.params.id, standard_id: formString(form, 'standardId') } },
				body: {
					status: STATUSES.find((x) => x === s) ?? 'not_reviewed',
					notes: formString(form, 'notes') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Recorded.' };
	},
	checks: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/clients/{id}/checks', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not run them.');
		return {
			message:
				data.started === 0
					? 'No check workflows to run.'
					: `Started ${data.started} ${data.started === 1 ? 'check' : 'checks'}; results land as they finish.`
		};
	},
	businessReview: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/business-reviews', {
			body: {
				orgId: event.params.id,
				templateId: formString(form, 'templateId'),
				ownerId: formString(form, 'ownerId') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/advisory/business-reviews/${data.id}`);
	},
	review: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/alignment-reviews', {
			body: {
				orgId: event.params.id,
				title: formString(form, 'title') || null,
				assigneeId: formString(form, 'assigneeId') || null,
				dueOn: formString(form, 'dueOn') || null,
				all: form.get('all') === 'on',
				runChecks: form.get('runChecks') === 'on'
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/advisory/alignment-reviews/${data.id}`);
	}
};
