import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import { assignees } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const policy = await client.GET('/api/v1/grc/policies/{id}', { params: { path: { id } } });
	if (!policy.data) error(policy.response.status === 404 ? 404 : 503, 'No such policy.');
	const orgId = policy.data.orgId;
	const canAssess = user.grantedPermissions.includes('grc:assess');
	const [attestations, contacts, controls, staff] = await Promise.all([
		client.GET('/api/v1/grc/policies/{id}/attestations', { params: { path: { id } } }),
		user.activeModules.includes('crm') && user.grantedPermissions.includes('crm:read')
			? client.GET('/api/v1/orgs/{id}/contacts', { params: { path: { id: orgId } } })
			: Promise.resolve({ data: undefined }),
		client.GET('/api/v1/grc/controls'),
		// Staff and teams to ask, for those who ask.
		canAssess ? assignees(event) : Promise.resolve({ people: [], teams: [] })
	]);
	return {
		policy: policy.data,
		attestations: attestations.data ?? [],
		contacts: (contacts.data?.items ?? []).map((c) => ({
			value: c.id,
			label: `${c.firstName} ${c.lastName}`.trim() || (c.email ?? 'Contact')
		})),
		controls: (controls.data ?? []).filter((c) => c.active),
		people: staff.people.filter((p) => p.value !== user.id),
		teams: staff.teams,
		canAssess,
		canManage: user.grantedPermissions.includes('grc:manage'),
		canSign:
			canAssess &&
			user.activeModules.includes('signing') &&
			user.grantedPermissions.includes('sign:send'),
		me: user.id
	};
};

const post = async (
	event: Parameters<Actions[string]>[0],
	path:
		| '/api/v1/grc/policies/{id}/approve'
		| '/api/v1/grc/policies/{id}/publish'
		| '/api/v1/grc/policies/{id}/retire'
		| '/api/v1/grc/policies/{id}/review',
	done: string
) => {
	const { error: problem, response } = await api(event).POST(path, {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!response.ok) return failed(response.status, problem, 'Could not do that.');
	return { message: done };
};

/** Who the Ask form names. */
const audience = (form: FormData) => ({
	contactIds: form.getAll('contactIds').map(String),
	allPortalContacts: form.get('allPortalContacts') === 'on',
	userIds: [
		...(form.get('askMe') === 'on' ? [formString(form, 'me')] : []),
		...form.getAll('userIds').map(String)
	],
	teamIds: form.getAll('teamIds').map(String)
});

export const actions: Actions = {
	draft: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/policies/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: { body: formString(form, 'body'), changes: formString(form, 'changes') || null }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save the draft.');
		return { message: 'Draft saved.' };
	},
	details: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/policies/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				orgId: formString(form, 'orgId'),
				title: formString(form, 'title'),
				category: formString(form, 'category') || null,
				ownerId: formString(form, 'ownerId') || null,
				reviewIntervalDays: Number(formString(form, 'reviewIntervalDays') || '365'),
				controlIds: form.getAll('controlIds').map(String)
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	approve: (event) => post(event, '/api/v1/grc/policies/{id}/approve', 'Approved.'),
	publish: (event) => post(event, '/api/v1/grc/policies/{id}/publish', 'Published.'),
	retire: (event) => post(event, '/api/v1/grc/policies/{id}/retire', 'Retired.'),
	review: (event) => post(event, '/api/v1/grc/policies/{id}/review', 'Reviewed.'),
	ask: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/policies/{id}/attestations', {
			params: { path: { id: event.params.id } },
			body: audience(form)
		});
		if (!data) return failed(response.status, problem, 'Could not ask them.');
		return { message: `Asked ${data.asked} ${data.asked === 1 ? 'person' : 'people'}.` };
	},
	// The same people, asked to sign the policy as a document instead: a
	// draft envelope opens to check and send.
	sign: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/sign/from-policy/{id}', {
			params: { path: { id: event.params.id } },
			body: audience(form)
		});
		if (!data) return failed(response.status, problem, 'Could not start an envelope.');
		redirect(303, `/signing/${data.id}`);
	}
};
