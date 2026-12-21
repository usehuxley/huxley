import { api } from '#lib/server/api.ts';
import {
	decideInConversation,
	deleteConversation,
	sayInConversation,
	startConversation
} from '#lib/server/assistant.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [list, orgs] = await Promise.all([
		client.GET('/api/v1/assistant/conversations'),
		client.GET('/api/v1/orgs')
	]);
	const id = event.url.searchParams.get('c');
	// Opened from a ticket or a client: what a new conversation is about.
	const ticketId = event.url.searchParams.get('ticket');
	const clientId = event.url.searchParams.get('client');
	let context: { kind: 'ticket' | 'client'; id: string; label: string } | null = null;
	// Asked about a record: its organization's AI provider answers.
	let recordOrg: string | null = null;
	if (ticketId) {
		const { data } = await client.GET('/api/v1/tickets/{id}', {
			params: { path: { id: ticketId } }
		});
		if (data) {
			context = { kind: 'ticket', id: data.id, label: `${data.reference} · ${data.title}` };
			recordOrg = data.orgId;
		}
	} else if (clientId) {
		const { data } = await client.GET('/api/v1/orgs/{id}', { params: { path: { id: clientId } } });
		if (data) {
			context = { kind: 'client', id: data.id, label: data.name };
			recordOrg = data.id;
		}
	}
	const conversation = id
		? ((await client.GET('/api/v1/assistant/conversations/{id}', { params: { path: { id } } }))
				.data ?? null)
		: null;
	const orgId = recordOrg ?? event.url.searchParams.get('org') ?? orgs.data?.[0]?.id ?? '';
	// Whether an AI provider answers where the chat works: the open
	// conversation's organization, or where a new one would start.
	const answeringOrg = conversation?.orgId ?? orgId;
	const availability = answeringOrg
		? await client.GET('/api/v1/assistant/availability', {
				params: { query: { orgId: answeringOrg } }
			})
		: null;
	return {
		conversations: list.data ?? [],
		conversation,
		context,
		orgId,
		// Unknown (no organization, or the check failed): let the chat say.
		provider: availability?.data?.provider ?? true
	};
};

export const actions: Actions = {
	start: (event) => startConversation(event, (id) => `/assistant?c=${id}`),
	say: sayInConversation,
	decide: decideInConversation,
	delete: (event) => deleteConversation(event, '/assistant')
};
