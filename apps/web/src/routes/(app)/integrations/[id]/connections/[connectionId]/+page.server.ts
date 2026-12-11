import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

/** Events per page of the inbox. */
const PAGE = 50;
const STATUSES = ['pending', 'dispatched', 'unhandled', 'rejected'] as const;

/**
 * A connection's integration events (ADR-129): the inbox of what the
 * vendor sent, one event opened beside it, and the inbound URL to give
 * the vendor.
 */
export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.connectionId;
	const search = event.url.searchParams;
	const type = search.get('type')?.trim() || undefined;
	const rawStatus = search.get('status') ?? '';
	const status = (STATUSES as readonly string[]).includes(rawStatus) ? rawStatus : undefined;
	const before = search.get('before') ?? undefined;
	const opened = search.get('event');

	const [connection, integration, endpoint, events, detail, orgs] = await Promise.all([
		client.GET('/api/v1/connections/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/integrations/{id}', { params: { path: { id: event.params.id } } }),
		client.GET('/api/v1/connections/{id}/event-endpoint', { params: { path: { id } } }),
		client.GET('/api/v1/connections/{id}/events', {
			params: { path: { id }, query: { type, status, before, limit: PAGE } }
		}),
		opened
			? client.GET('/api/v1/connections/{id}/events/{event_id}', {
					params: { path: { id, event_id: opened } }
				})
			: null,
		client.GET('/api/v1/orgs')
	]);
	if (connection.response.status === 404) error(404, 'Connection not found.');
	if (!connection.data || !integration.data || !endpoint.data) {
		error(503, 'Could not load the connection.');
	}
	if (connection.data.integrationId !== event.params.id) error(404, 'Connection not found.');
	const list = events.data ?? [];
	return {
		connection: connection.data,
		integration: integration.data,
		endpoint: endpoint.data,
		events: list,
		more: list.length === PAGE ? list[list.length - 1].id : null,
		opened: detail?.data ?? null,
		filters: { type: type ?? '', status: status ?? '', before: before ?? '' },
		orgName: orgs.data?.find((o) => o.id === connection.data.orgId)?.name ?? null,
		origin: event.url.origin
	};
};

export const actions: Actions = {
	/** Dispatches a received event again. */
	replay: async (event) => {
		const eventId = formString(await event.request.formData(), 'eventId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/connections/{id}/events/{event_id}/replay', {
			params: { path: { id: event.params.connectionId, event_id: eventId } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not replay it.') });
		}
		const n = data.runIds.length;
		return {
			message:
				n === 0
					? 'Replayed. No workflow wanted it this time either.'
					: `Replayed: started ${n} run${n === 1 ? '' : 's'}.`
		};
	},
	/** Shows the generated secret, for pasting into the vendor's settings. */
	secret: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/connections/{id}/event-endpoint/secret', {
			params: { path: { id: event.params.connectionId } }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not show the secret.')
			});
		}
		return { secret: data.secret };
	}
};
