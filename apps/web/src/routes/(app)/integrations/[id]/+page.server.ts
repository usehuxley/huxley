import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { connectionFromForm, profileOf } from '#lib/integrations/connections.ts';
import { specFrom } from '#lib/integrations/spec.ts';
import { paginationFromForm, samePagination } from '#lib/integrations/pagination.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { routeChoices } from '#lib/server/route-choices.ts';
import type { Actions, PageServerLoad, RequestEvent } from './$types';

/** Asks the API for a pagination guess for action `key`. */
async function detect(
	event: RequestEvent,
	key: string,
	body: { connectionId?: string; inputs?: Record<string, unknown> }
) {
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/integrations/{id}/actions/{key}/detect-pagination', {
		params: { path: { id: event.params.id, key } },
		body
	});
	if (!data) {
		return fail(response.status, {
			detectKey: key,
			detectMessage: problemMessage(problem, 'Could not make a guess.')
		});
	}
	return { detected: { key, ...data } };
}

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { path: { id: event.params.id } };
	const [integration, versions, connections, orgs, redirect] = await Promise.all([
		client.GET('/api/v1/integrations/{id}', { params }),
		client.GET('/api/v1/integrations/{id}/versions', { params }),
		client.GET('/api/v1/connections', {
			params: { query: { integrationId: event.params.id } }
		}),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/connections/oauth-redirect')
	]);
	if (integration.response.status === 404) error(404, 'Integration not found.');
	if (!integration.data) error(503, 'Could not load the integration.');
	// An MCP server's tools, as last listed (never calls the server here).
	const mcp =
		integration.data.definition.sourceFormat === 'mcp'
			? await client.GET('/api/v1/integrations/mcp/tools', {
					params: {
						query: {
							orgId: integration.data.orgId,
							server: integration.data.key,
							cachedOnly: true
						}
					}
				})
			: null;
	// An AI provider's models, as last listed (ADR-140).
	const ai = integration.data.definition.ai
		? await aiModels(event, integration.data.orgId, integration.data.key, false)
		: null;
	return {
		ai,
		// A routed connection's devices and sites (ADR-151, ADR-162).
		routes: await routeChoices(event, integration.data.definition),
		mcpTools: mcp?.data ?? null,
		mcpError: mcp && !mcp.data ? problemMessage(mcp.error, 'Could not read its tools.') : null,
		signedIn: event.url.searchParams.get('signedIn'),
		integration: integration.data,
		versions: versions.data ?? [],
		connections: connections.data ?? [],
		orgs: orgs.data ?? [],
		// The redirect URI to register with providers for OAuth sign-in.
		redirectUri: redirect.data?.redirectUri ?? null
	};
};

/** An AI provider's models through its nearest connection: as last listed,
 * or asked for now with `refresh`. */
async function aiModels(event: RequestEvent, orgId: string, integration: string, refresh: boolean) {
	const { data, error: problem } = await api(event).GET('/api/v1/integrations/ai/models', {
		params: { query: { orgId, integration, refresh, cachedOnly: !refresh } }
	});
	if (!data) {
		return { models: [], fetchedAt: null, error: problemMessage(problem, 'No connection yet.') };
	}
	return { models: data.models, fetchedAt: data.fetchedAt ?? null, error: data.error ?? null };
}

export const actions: Actions = {
	/** Asks an AI provider for its models now. */
	refreshModels: async (event) => {
		const form = await event.request.formData();
		const models = await aiModels(
			event,
			formString(form, 'orgId'),
			formString(form, 'integration'),
			true
		);
		return { models };
	},
	/** Lists an MCP server's tools again, through the connection workflows here use. */
	/** Connects through a connection and asks the server its version (ADR-143). */
	testDatabase: async (event) => {
		const form = await event.request.formData();
		const client = api(event);
		const integration = await client.GET('/api/v1/integrations/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!integration.data) return fail(404, { databaseTest: null });
		const connection = formString(form, 'connection').trim();
		const {
			data,
			error: problem,
			response
		} = await client.POST('/api/v1/integrations/databases/test', {
			body: {
				orgId: integration.data.orgId,
				database: integration.data.key,
				connection: connection || null
			}
		});
		if (!data) {
			return fail(response.status, {
				databaseTest: {
					ok: false,
					message: problemMessage(problem, 'Could not test the connection.')
				}
			});
		}
		return { databaseTest: data };
	},
	/** Sends `{ __typename }` through a connection to a GraphQL API (sc-375). */
	testGraphql: async (event) => {
		const form = await event.request.formData();
		const client = api(event);
		const integration = await client.GET('/api/v1/integrations/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!integration.data) return fail(404, { graphqlTest: null });
		// A connection by id: a client's own is tested as that client's
		// workflows would use it, from the client's organization (sc-392).
		const connectionId = formString(form, 'connection').trim();
		let orgId = integration.data.orgId;
		let connection: string | null = null;
		if (connectionId) {
			const found = await client.GET('/api/v1/connections/{id}', {
				params: { path: { id: connectionId } }
			});
			if (!found.data || found.data.integrationId !== integration.data.id) {
				return fail(404, { graphqlTest: { ok: false, message: 'Connection not found.' } });
			}
			orgId = found.data.orgId;
			connection = found.data.key;
		}
		const {
			data,
			error: problem,
			response
		} = await client.POST('/api/v1/integrations/graphql/test', {
			body: { orgId, api: integration.data.key, connection }
		});
		if (!data) {
			return fail(response.status, {
				graphqlTest: {
					ok: false,
					message: problemMessage(problem, 'Could not test the connection.')
				}
			});
		}
		return { graphqlTest: data };
	},
	/** Turns a GraphQL API's persisted queries on or off: a new version. */
	graphqlSettings: async (event) => {
		const form = await event.request.formData();
		const baseVersion = Number(formString(form, 'baseVersion')) || null;
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/integrations/{id}/graphql/settings',
			{
				params: { path: { id: event.params.id } },
				body: { persistedQueries: formString(form, 'persistedQueries') === 'on', baseVersion }
			}
		);
		if (!response.ok) {
			return fail(response.status, {
				graphqlSettingsMessage: problemMessage(problem, 'Could not change the settings.')
			});
		}
		return { graphqlSettingsSaved: true };
	},
	/** Makes a GraphQL API's operations its actions (or takes them away). */
	graphqlOperations: async (event) => {
		const form = await event.request.formData();
		const baseVersion = Number(formString(form, 'baseVersion')) || null;
		const connection = formString(form, 'connection').trim();
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/integrations/{id}/graphql/operations',
			{
				params: { path: { id: event.params.id } },
				body: {
					connection: connection || null,
					remove: formString(form, 'remove') === 'on',
					baseVersion
				}
			}
		);
		if (!response.ok) {
			return fail(response.status, {
				graphqlOperationsMessage: problemMessage(problem, 'Could not make the actions.')
			});
		}
		return { graphqlOperationsSaved: true };
	},
	listTools: async (event) => {
		const client = api(event);
		const integration = await client.GET('/api/v1/integrations/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!integration.data) return fail(404, { mcpError: 'Integration not found.' });
		const {
			data,
			error: problem,
			response
		} = await client.GET('/api/v1/integrations/mcp/tools', {
			params: {
				query: {
					orgId: integration.data.orgId,
					server: integration.data.key,
					refresh: true
				}
			}
		});
		if (!data) {
			return fail(response.status, {
				mcpError: problemMessage(problem, 'Could not list the tools.')
			});
		}
		return { mcpTools: data };
	},
	/** Shows what a newer spec would change; nothing is saved yet. */
	preview: async (event) => {
		const spec = await specFrom(await event.request.formData());
		if (!spec.trim()) return fail(400, { message: 'Give the new spec (paste or upload).' });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/{id}/preview', {
			params: { path: { id: event.params.id } },
			body: { spec }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not read it.') });
		}
		return { preview: data, spec };
	},
	/** Applies a previewed spec, if the integration hasn't changed since. */
	update: async (event) => {
		const form = await event.request.formData();
		const spec = formString(form, 'spec');
		const baseVersion = Number(formString(form, 'baseVersion')) || null;
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/integrations/{id}/spec', {
			params: { path: { id: event.params.id } },
			body: { spec, baseVersion }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not apply it.') });
		}
		return { message: `Imported as version ${data.currentVersion}.` };
	},
	connect: async (event) => {
		const form = await event.request.formData();
		const client = api(event);
		const integration = await client.GET('/api/v1/integrations/{id}', {
			params: { path: { id: event.params.id } }
		});
		const scheme = integration.data?.definition.authSchemes.find(
			(s) => s.key === formString(form, 'authScheme')
		);
		const connection = connectionFromForm(
			form,
			scheme,
			integration.data ? profileOf(integration.data.definition) : null
		);
		if (!connection.name) return fail(400, { connectMessage: 'Give the connection a name.' });
		const {
			data,
			error: problem,
			response
		} = await client.POST('/api/v1/connections', {
			body: {
				orgId: formString(form, 'orgId'),
				integrationId: event.params.id,
				connection
			}
		});
		if (!data) {
			return fail(response.status, {
				connectMessage: problemMessage(problem, 'Could not create the connection.')
			});
		}
		return { message: `Connection ${data.name} created.` };
	},
	/** Sends the browser to the provider to sign the connection in. */
	signIn: async (event) => {
		const id = formString(await event.request.formData(), 'connectionId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/connections/{id}/sign-in', {
			params: { path: { id } }
		});
		if (!data) {
			return fail(response.status, {
				connectMessage: problemMessage(problem, 'Could not start the sign-in.')
			});
		}
		// The provider's sign-in page: another site by design.
		redirect(303, data.authorizeUrl, { external: true });
	},
	/** Lists the tenants a signed-in connection reaches, to choose one. */
	tenants: async (event) => {
		const id = formString(await event.request.formData(), 'connectionId');
		const {
			data,
			error: problem,
			response
		} = await api(event).GET('/api/v1/connections/{id}/tenants', {
			params: { path: { id } }
		});
		if (!data) {
			return fail(response.status, {
				tenantFor: id,
				tenantMessage: problemMessage(problem, 'Could not list them.')
			});
		}
		return { tenantFor: id, tenants: data };
	},
	/** Saves the tenant a connection works in. */
	setTenant: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'connectionId');
		const [tenantId, ...name] = formString(form, 'tenant').split('\n');
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/connections/{id}/tenant', {
			params: { path: { id } },
			body: { tenantId: tenantId || null, tenantName: name.join('\n') || null }
		});
		if (!data) {
			return fail(response.status, {
				tenantFor: id,
				tenantMessage: problemMessage(problem, 'Could not save it.')
			});
		}
		return {
			tenantFor: id,
			tenantSaved: `Saved: ${data.name} works in ${data.tenantName ?? data.tenantId ?? 'no tenant'}.`
		};
	},
	disconnect: async (event) => {
		const id = formString(await event.request.formData(), 'connectionId');
		const { response, error: problem } = await api(event).DELETE('/api/v1/connections/{id}', {
			params: { path: { id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				connectMessage: problemMessage(problem, 'Could not delete it.')
			});
		}
		return { message: 'Connection deleted.' };
	},
	editAction: async (event) => {
		const form = await event.request.formData();
		const key = formString(form, 'key');
		const client = api(event);
		const params = { path: { id: event.params.id } };
		const current = await client.GET('/api/v1/integrations/{id}', { params });
		if (!current.data) return fail(404, { message: 'Integration not found.' });
		const actions = { ...(current.data.overlay.actions ?? {}) };
		const rateLimit = current.data.overlay.rateLimit ?? null;
		// Pagination the spec already gives isn't repeated in the overlay, so
		// a newer spec's can still apply.
		const fromSpec = actions[key]?.pagination
			? null
			: current.data.definition.actions.find((a) => a.key === key)?.pagination;
		const pagination = paginationFromForm(form);
		actions[key] = {
			name: formString(form, 'name') || null,
			group: formString(form, 'group') || null,
			description: formString(form, 'description') || null,
			hidden: form.get('hidden') === 'on',
			pagination: fromSpec && samePagination(pagination, fromSpec) ? null : pagination
		};
		const {
			data,
			error: problem,
			response
		} = await client.PUT('/api/v1/integrations/{id}/overlay', {
			params,
			body: { actions, rateLimit, events: current.data.overlay.events ?? null }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: `Saved your changes to ${key}.` };
	},
	/** Guesses the action's pagination from the spec; nothing is saved. */
	detectPagination: async (event) => {
		const key = formString(await event.request.formData(), 'key');
		return detect(event, key, {});
	},
	/** Guesses it from one real call through a connection (GET actions). */
	tryPagination: async (event) => {
		const form = await event.request.formData();
		const key = formString(form, 'key');
		const connectionId = formString(form, 'tryConnection');
		const text = formString(form, 'tryInputs').trim();
		let inputs: Record<string, unknown> | undefined;
		if (text) {
			try {
				inputs = JSON.parse(text) as Record<string, unknown>;
			} catch {
				return fail(400, { detectKey: key, detectMessage: 'Inputs must be JSON.' });
			}
		}
		if (!connectionId) {
			return fail(400, { detectKey: key, detectMessage: 'Choose a connection.' });
		}
		return detect(event, key, { connectionId, inputs });
	},
	rateLimit: async (event) => {
		const form = await event.request.formData();
		const requests = Number(formString(form, 'requests'));
		const perSeconds = Number(formString(form, 'perSeconds'));
		const client = api(event);
		const params = { path: { id: event.params.id } };
		const current = await client.GET('/api/v1/integrations/{id}', { params });
		if (!current.data) return fail(404, { message: 'Integration not found.' });
		const rateLimit = requests > 0 && perSeconds > 0 ? { requests, perSeconds } : null;
		const {
			data,
			error: problem,
			response
		} = await client.PUT('/api/v1/integrations/{id}/overlay', {
			params,
			body: {
				actions: current.data.overlay.actions ?? {},
				rateLimit,
				events: current.data.overlay.events ?? null
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return {
			message: rateLimit
				? `At most ${requests} calls per ${perSeconds}s per connection.`
				: 'No rate limit.'
		};
	},
	setCurrent: async (event) => {
		const version = Number(formString(await event.request.formData(), 'version'));
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/integrations/{id}/current', {
			params: { path: { id: event.params.id } },
			body: { version }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not switch.') });
		}
		return { message: `Version ${version} is current.` };
	}
};
