import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { Actions, PageServerLoad, RequestEvent } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const client = api(event);
	const id = event.params.id;
	const review = await client.GET('/api/v1/advisory/business-reviews/{id}', {
		params: { path: { id } }
	});
	if (!review.data) error(review.response.status === 404 ? 404 : 503, 'No such review.');
	const orgId = review.data.orgId;
	const [contacts, users] = await Promise.all([
		user.activeModules.includes('crm') && user.grantedPermissions.includes('crm:read')
			? client.GET('/api/v1/orgs/{id}/contacts', { params: { path: { id: orgId } } })
			: Promise.resolve({ data: undefined }),
		client.GET('/api/v1/users', { params: { query: { limit: 200 } } })
	]);
	return {
		review: review.data,
		contacts: (contacts.data?.items ?? []).map((c) => ({
			value: c.id,
			label: `${c.firstName} ${c.lastName}`.trim() || (c.email ?? 'Contact')
		})),
		people: (users.data?.items ?? [])
			.filter((u) => u.status === 'active' && u.kind === 'human')
			.map((u) => ({ value: u.id, label: u.displayName })),
		me: user.id,
		...access
	};
};

const post = async (
	event: RequestEvent,
	path:
		| '/api/v1/advisory/business-reviews/{id}/assemble'
		| '/api/v1/advisory/business-reviews/{id}/deliver'
		| '/api/v1/advisory/business-reviews/{id}/cancel',
	done: string
) => {
	const { error: problem, response } = await api(event).POST(path, {
		params: { path: { id: event.params.id } }
	});
	if (!response.ok) return failed(response.status, problem, 'Could not do that.');
	return { message: done };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const meeting = formString(form, 'meetingAt');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/business-reviews/{id}',
			{
				params: { path: { id: event.params.id } },
				body: {
					title: formString(form, 'title'),
					periodStart: formString(form, 'periodStart'),
					periodEnd: formString(form, 'periodEnd'),
					ownerId: formString(form, 'ownerId') || null,
					dueOn: formString(form, 'dueOn') || null,
					meetingAt: meeting ? new Date(meeting).toISOString() : null,
					location: formString(form, 'location') || null,
					summary: formString(form, 'summary') || null,
					talkingPoints: formString(form, 'talkingPoints') || null,
					notes: formString(form, 'notes') || null,
					shared: form.get('shared') === 'on'
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	assemble: (event) =>
		post(event, '/api/v1/advisory/business-reviews/{id}/assemble', 'Refreshed from live data.'),
	deliver: (event) =>
		post(
			event,
			'/api/v1/advisory/business-reviews/{id}/deliver',
			'Delivered. The client can see it in the portal.'
		),
	cancel: (event) => post(event, '/api/v1/advisory/business-reviews/{id}/cancel', 'Cancelled.'),
	ready: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/business-reviews/{id}/ready',
			{ params: { path: { id: event.params.id } }, body: { ready: form.get('ready') === 'true' } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not do that.');
		return { message: 'Saved.' };
	},
	attendee: async (event) => {
		const form = await event.request.formData();
		const who = formString(form, 'who');
		const [kind, id] = who.split(':');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/business-reviews/{id}/attendees',
			{
				params: { path: { id: event.params.id } },
				body: kind === 'user' ? { userId: id } : { contactId: id }
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not add them.');
		return { message: 'Added.' };
	},
	attendance: async (event) => {
		const form = await event.request.formData();
		const value = formString(form, 'attended');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/review-attendees/{id}',
			{
				params: { path: { id: formString(form, 'id') } },
				body: {
					attended: value === 'yes' ? true : value === 'no' ? false : null,
					remove: value === 'remove'
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	action: async (event) => {
		const form = await event.request.formData();
		const owner = formString(form, 'owner');
		const [kind, id] = owner.split(':');
		const { error: problem, response } = await api(event).POST('/api/v1/advisory/action-items', {
			body: {
				orgId: formString(form, 'orgId'),
				reviewId: event.params.id,
				title: formString(form, 'title'),
				side: kind === 'contact' ? 'client' : 'msp',
				ownerUserId: kind === 'user' ? id : null,
				ownerContactId: kind === 'contact' ? id : null,
				dueOn: formString(form, 'dueOn') || null
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added.' };
	},
	actionStatus: async (event) => {
		const form = await event.request.formData();
		const s = formString(form, 'status');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/action-items/{id}',
			{
				params: { path: { id: formString(form, 'id') } },
				body: { status: s === 'done' ? 'done' : s === 'cancelled' ? 'cancelled' : 'open' }
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	draftSummary: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/business-reviews/{id}/draft-summary', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not draft it.');
		return {
			message: 'Drafted. Check it, then save.',
			summary: data.summary,
			talkingPoints: data.talkingPoints,
			facts: data.facts
		};
	},
	proposeTimes: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/business-reviews/{id}/propose-times', {
			params: { path: { id: event.params.id } },
			body: { minutes: Number(formString(form, 'minutes') || '60') }
		});
		if (!data) return failed(response.status, problem, 'Could not check calendars.');
		return {
			message: data.slots.length
				? `Found ${data.slots.length} times.`
				: 'No time works for everyone in two weeks.',
			slots: data.slots,
			checked: data.people
		};
	},
	decide: async (event) => {
		const form = await event.request.formData();
		const d = formString(form, 'decision');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/recommendations/{id}/decision',
			{
				params: { path: { id: formString(form, 'recommendationId') } },
				body: {
					decision: d === 'approve' ? 'approve' : d === 'decline' ? 'decline' : 'defer',
					reviewId: event.params.id,
					onBehalfOf: formString(form, 'onBehalfOf') || null,
					note: formString(form, 'note') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Recorded.' };
	}
};
