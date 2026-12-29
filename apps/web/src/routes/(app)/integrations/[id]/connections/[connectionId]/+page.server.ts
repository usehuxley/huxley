import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { connectionFromForm, profileOf } from '#lib/integrations/connections.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { routeChoices } from '#lib/server/route-choices.ts';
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
	// The event endpoint's URL carries the hook token: closed while
	// impersonating (ADR-144), so the setup panel says so.
	const { user } = await event.parent();
	const endpointBlocked = Boolean(user.impersonation);

	const [connection, integration, endpoint, events, detail, orgs] = await Promise.all([
		client.GET('/api/v1/connections/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/integrations/{id}', { params: { path: { id: event.params.id } } }),
		endpointBlocked
			? null
			: client.GET('/api/v1/connections/{id}/event-endpoint', { params: { path: { id } } }),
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
	if (!connection.data || !integration.data || (!endpointBlocked && !endpoint?.data)) {
		error(503, 'Could not load the connection.');
	}
	if (connection.data.integrationId !== event.params.id) error(404, 'Connection not found.');
	const list = events.data ?? [];
	return {
		// A routed connection's devices and sites (ADR-151, ADR-162).
		routes: await routeChoices(event, integration.data.definition),
		connection: connection.data,
		integration: integration.data,
		endpoint: endpoint?.data ?? null,
		events: list,
		more: list.length === PAGE ? list[list.length - 1].id : null,
		opened: detail?.data ?? null,
		filters: { type: type ?? '', status: status ?? '', before: before ?? '' },
		orgName: orgs.data?.find((o) => o.id === connection.data.orgId)?.name ?? null,
		origin: event.url.origin
	};
};

export const actions: Actions = {
	/**
	 * Changes the connection's settings and credentials. Secrets left empty
	 * keep their stored value (the API's rule); the page never sees them.
	 */
	edit: async (event) => {
		const form = await event.request.formData();
		const client = api(event);
		const integration = await client.GET('/api/v1/integrations/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!integration.data) return fail(404, { editMessage: 'Integration not found.' });
		const scheme = integration.data.definition.authSchemes.find(
			(s) => s.key === formString(form, 'authScheme')
		);
		const connection = connectionFromForm(form, scheme, profileOf(integration.data.definition));
		if (!connection.name) return fail(400, { editMessage: 'Give the connection a name.' });
		// The events' secret field goes with any auth scheme.
		const eventField = formString(form, 'eventSecretField');
		const eventSecret = eventField ? formString(form, `field.${eventField}`).trim() : '';
		if (eventSecret) connection.secrets[eventField] = eventSecret;
		const {
			data,
			error: problem,
			response
		} = await client.PUT('/api/v1/connections/{id}', {
			params: { path: { id: event.params.connectionId } },
			body: connection
		});
		if (!data) {
			return fail(response.status, {
				editMessage: problemMessage(problem, 'Could not save the connection.')
			});
		}
		return { message: `Saved ${data.name}.` };
	},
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
