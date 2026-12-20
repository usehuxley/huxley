// Escalating a ticket from its page (sc-183): where it stands, and the
// form actions for escalating, asking, approving, declining and
// withdrawing. Failures and successes come back under `escalation`.
import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** A ticket's escalation: its tiers, the pending request, what you may do. */
export async function escalationFor(event: RequestEvent, id: string) {
	const { data } = await api(event).GET('/api/v1/tickets/{id}/escalation', {
		params: { path: { id } }
	});
	return data ?? null;
}

type Event = RequestEvent<{ id: string }>;

function outcome(response: Response, ok: number, problem: unknown, fallback: string, done: string) {
	if (response.status !== ok) {
		return fail(response.status, {
			escalation: { message: problemMessage(problem, fallback) }
		});
	}
	return { escalation: { done } };
}

export const escalationActions = {
	escalate: async (event: Event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/tickets/{id}/escalate', {
			params: { path: { id: event.params.id } },
			body: { reason: formString(form, 'reason') }
		});
		return outcome(response, 200, problem, 'Could not escalate the ticket.', 'escalated');
	},
	requestEscalation: async (event: Event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/tickets/{id}/escalation-request',
			{
				params: { path: { id: event.params.id } },
				body: { reason: formString(form, 'reason') }
			}
		);
		return outcome(response, 201, problem, 'Could not ask for escalation.', 'requested');
	},
	approveEscalation: async (event: Event) => {
		const form = await event.request.formData();
		const note = formString(form, 'note');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/tickets/{id}/escalation-request/approve',
			{ params: { path: { id: event.params.id } }, body: { note: note || null } }
		);
		return outcome(response, 200, problem, 'Could not approve the request.', 'approved');
	},
	declineEscalation: async (event: Event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/tickets/{id}/escalation-request/decline',
			{
				params: { path: { id: event.params.id } },
				body: { note: formString(form, 'note') }
			}
		);
		return outcome(response, 200, problem, 'Could not decline the request.', 'declined');
	},
	withdrawEscalation: async (event: Event) => {
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/tickets/{id}/escalation-request',
			{ params: { path: { id: event.params.id } } }
		);
		return outcome(response, 200, problem, 'Could not withdraw the request.', 'withdrawn');
	}
};
