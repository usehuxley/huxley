import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { specFrom } from '#lib/integrations/spec.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { DATABASE_ENGINES, type DatabaseEngine } from '#lib/integrations/databases.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

const DATABASE_ENGINE_KEYS = DATABASE_ENGINES.map((e) => e.value);

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [integrations, orgs, connections] = await Promise.all([
		client.GET('/api/v1/integrations/overview'),
		client.GET('/api/v1/orgs'),
		// Empty without connection:read: the list then shows no connections.
		client.GET('/api/v1/connections')
	]);
	if (!integrations.data) error(503, 'Could not load integrations.');
	// Integrations come as packs: those in the configured registries whose
	// newest version adds one (empty without pack:install).
	const root = orgs.data?.[0]?.id;
	const registries = root
		? ((await client.GET('/api/v1/packs/registry', { params: { query: { orgId: root } } })).data ??
			[])
		: [];
	const fromRegistries = registries.flatMap((registry) =>
		registry.packs
			.filter((pack) => (pack.versions[0]?.contents.integrations ?? []).length > 0)
			.map((pack) => ({
				registry: registry.registry,
				registryName: registry.name,
				key: pack.key,
				name: pack.name,
				description: pack.description,
				version: pack.versions[0].version,
				integrations: pack.versions[0].contents.integrations ?? []
			}))
	);
	return {
		integrations: integrations.data,
		connections: connections.data ?? [],
		orgs: orgs.data ?? [],
		fromRegistries,
		registriesConfigured: registries.length > 0
	};
};

/** How a new MCP server's connections sign in, from the Add MCP Server form. */
function mcpAuth(form: FormData) {
	switch (formString(form, 'auth')) {
		case 'bearer':
			return { type: 'bearer' as const };
		case 'header':
			return { type: 'header' as const, name: formString(form, 'headerName').trim() };
		case 'oauth2':
			return {
				type: 'oauth2' as const,
				authorizationUrl: formString(form, 'authorizationUrl').trim(),
				tokenUrl: formString(form, 'tokenUrl').trim(),
				scopes: formString(form, 'scopes')
					.split(/[\s,]+/)
					.filter(Boolean),
				registrationUrl: formString(form, 'registrationUrl').trim() || null,
				clientIdMetadataDocument: form.get('clientIdMetadataDocument') === 'on'
			};
		default:
			return { type: 'none' as const };
	}
}

/** How a new GraphQL API's connections sign in, from the Add GraphQL API form (sc-356). */
function graphqlAuth(form: FormData) {
	const scopes = formString(form, 'scopes')
		.split(/[\s,]+/)
		.filter(Boolean);
	switch (formString(form, 'auth')) {
		case 'bearer':
			return { type: 'bearer' as const };
		case 'basic':
			return { type: 'basic' as const };
		case 'header':
			return { type: 'header' as const, name: formString(form, 'headerName').trim() };
		case 'oauth2ClientCredentials':
			return {
				type: 'oauth2ClientCredentials' as const,
				tokenUrl: formString(form, 'tokenUrl').trim(),
				scopes
			};
		case 'oauth2':
			return {
				type: 'oauth2' as const,
				authorizationUrl: formString(form, 'authorizationUrl').trim(),
				tokenUrl: formString(form, 'tokenUrl').trim(),
				scopes
			};
		default:
			return { type: 'none' as const };
	}
}

const AI_PROVIDERS = [
	'anthropic',
	'openai',
	'azure_openai',
	'gemini',
	'voyage',
	'bedrock',
	'openai_compatible'
] as const;
type AiProviderKind = (typeof AI_PROVIDERS)[number];
type BedrockCredentials = components['schemas']['BedrockCredentials'];

export const actions: Actions = {
	addAi: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const kind = formString(form, 'provider');
		if (!orgId || !(AI_PROVIDERS as readonly string[]).includes(kind)) {
			return fail(400, { aiMessage: 'Choose an organization and a provider.' });
		}
		const optional = (name: string) => formString(form, name).trim() || null;
		const bedrock = kind === 'bedrock';
		const awsCredentials = bedrock
			? ((optional('awsCredentials') ?? 'access_key') as BedrockCredentials)
			: null;
		const apiKey = awsCredentials === 'server_role' ? null : optional('apiKey');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/ai', {
			body: {
				orgId,
				provider: kind as AiProviderKind,
				title: optional('title'),
				url: optional('url'),
				region: kind === 'bedrock' ? optional('region') : null,
				key: optional('key'),
				apiKey,
				accessKeyId: awsCredentials === 'access_key' ? optional('accessKeyId') : null,
				awsCredentials,
				roleArn: bedrock && awsCredentials !== 'api_key' ? optional('roleArn') : null,
				externalId: bedrock && awsCredentials !== 'api_key' ? optional('externalId') : null,
				// A server without a key still gets a connection.
				connection: apiKey ? null : {}
			}
		});
		if (!data) {
			return fail(response.status, {
				aiMessage: problemMessage(problem, 'Could not add the AI provider.')
			});
		}
		redirect(303, `/integrations/${data.integration.id}`);
	},
	addStorage: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const provider = formString(form, 'provider');
		if (!orgId || (provider !== 's3' && provider !== 'azure_blob')) {
			return fail(400, { storageMessage: 'Choose an organization and a provider.' });
		}
		const optional = (name: string) => formString(form, name).trim() || null;
		const secret = optional('secret');
		const auth = formString(form, 'auth');
		const credentials =
			secret === null
				? null
				: auth === 'keys'
					? {
							type: 'keys' as const,
							accessKeyId: formString(form, 'accessKeyId').trim(),
							secretAccessKey: secret
						}
					: auth === 'sas'
						? { type: 'sas' as const, token: secret }
						: auth === 'shared_key'
							? { type: 'shared_key' as const, accountKey: secret }
							: null;
		const s3 = provider === 's3';
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/storage', {
			body: {
				orgId,
				provider,
				key: optional('key'),
				title: optional('title'),
				url: optional('url'),
				region: s3 ? optional('region') : null,
				pathStyle: s3 ? form.get('pathStyle') === 'on' : null,
				account: s3 ? null : optional('account'),
				bucket: optional('bucket'),
				credentials
			}
		});
		if (!data) {
			return fail(response.status, {
				storageMessage: problemMessage(problem, 'Could not add the storage.')
			});
		}
		redirect(303, `/integrations/${data.integration.id}`);
	},
	addDatabase: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const engine = formString(form, 'engine');
		const host = formString(form, 'host').trim();
		if (!orgId || !(DATABASE_ENGINE_KEYS as readonly string[]).includes(engine) || !host) {
			return fail(400, { databaseMessage: 'Choose an organization, an engine and the host.' });
		}
		const optional = (name: string) => formString(form, name).trim() || null;
		const port = Number(formString(form, 'port'));
		const tls = formString(form, 'tls');
		const username = optional('username');
		const password = formString(form, 'password') || null;
		const auth = formString(form, 'auth');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/databases', {
			body: {
				orgId,
				engine: engine as DatabaseEngine,
				title: optional('title'),
				key: optional('key'),
				host,
				port: Number.isInteger(port) && port > 0 ? port : null,
				database: optional('database'),
				region: engine === 'dynamodb' ? optional('region') : null,
				auth: auth === 'sas' || auth === 'entra' || auth === 'iam' ? auth : null,
				tenant: auth === 'entra' ? optional('tenant') : null,
				dbUser: auth === 'entra' || auth === 'iam' ? optional('dbUser') : null,
				roleArn: optional('roleArn'),
				tls: tls === 'require' || tls === 'disable' ? tls : 'verify',
				tlsCa: tls === 'verify' ? optional('tlsCa') : null,
				readOnly: form.get('readOnly') === 'on',
				...(engine === 'redis'
					? {
							sentinelMaster: optional('sentinelMaster'),
							sentinels: formString(form, 'sentinels')
								.split(',')
								.map((s) => s.trim())
								.filter(Boolean),
							readFrom: form.get('readFromReplicas') === 'on' ? 'replica' : 'primary'
						}
					: {}),
				username,
				password,
				// A Redis server without a password still gets a connection.
				connection: engine === 'redis' && form.get('noPassword') === 'on' ? {} : null
			}
		});
		if (!data) {
			return fail(response.status, {
				databaseMessage: problemMessage(problem, 'Could not add the database.')
			});
		}
		redirect(303, `/integrations/${data.integration.id}`);
	},
	addMcp: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const name = formString(form, 'name').trim();
		const url = formString(form, 'url').trim();
		if (!orgId || !name || !url) {
			return fail(400, { mcpMessage: 'Give the server a name and its URL.' });
		}
		const key = formString(form, 'key').trim();
		const description = formString(form, 'description').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/mcp', {
			body: {
				orgId,
				name,
				url,
				key: key || null,
				description: description || null,
				auth: mcpAuth(form)
			}
		});
		if (!data) {
			return fail(response.status, {
				mcpMessage: problemMessage(problem, 'Could not add the MCP server.')
			});
		}
		redirect(303, `/integrations/${data.id}`);
	},
	addGraphql: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const name = formString(form, 'name').trim();
		const url = formString(form, 'url').trim();
		if (!orgId || !name || !url) {
			return fail(400, { graphqlMessage: 'Give the API a name and its URL.' });
		}
		const key = formString(form, 'key').trim();
		const description = formString(form, 'description').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations/graphql', {
			body: {
				orgId,
				name,
				url,
				key: key || null,
				description: description || null,
				auth: graphqlAuth(form),
				persistedQueries: form.get('persistedQueries') === 'on'
			}
		});
		if (!data) {
			return fail(response.status, {
				graphqlMessage: problemMessage(problem, 'Could not add the GraphQL API.')
			});
		}
		redirect(303, `/integrations/${data.id}`);
	},
	import: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const key = formString(form, 'key').trim();
		const spec = await specFrom(form);
		if (!orgId || !spec.trim()) {
			return fail(400, { message: 'Choose an organization and give a spec (paste or upload).' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations', {
			body: { orgId, key: key || null, spec }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not import the spec.')
			});
		}
		redirect(303, `/integrations/${data.id}`);
	}
};
