/**
 * The fields a connection asks for, per auth kind. Mirrors
 * `huxley_integrations::connections::fields`.
 */
import type { components } from '@usehuxley/api-client';

type AuthScheme = components['schemas']['AuthScheme'];

/**
 * What a special integration says it is: an AI provider's `definition.ai`
 * (ADR-140), a storage integration's `definition.storage` (ADR-142), a
 * database's `definition.database` (ADR-143), or a GraphQL API (ADR-159).
 */
type AiProfile = { provider?: string; engine?: string; graphql?: boolean } | null | undefined;

/** The profile of a definition, for the functions below. */
export function profileOf(definition: {
	ai?: { provider?: string } | null;
	storage?: { provider?: string } | null;
	database?: { engine?: string } | null;
	sourceFormat?: string;
}): AiProfile {
	if (definition.sourceFormat === 'graphql') return { graphql: true };
	return definition.ai ?? definition.storage ?? definition.database ?? null;
}

/**
 * Amazon Bedrock connections hold an AWS access key in basic auth's fields,
 * or a Bedrock API key as a bearer token, or nothing (the server's own AWS
 * role); with any of the first and last, a role to assume.
 */
const awsKeys = (ai: AiProfile) => ai?.provider === 'bedrock';
/** S3 storage connections hold an AWS access key in basic auth's fields (ADR-142). */
const s3Keys = (ai: AiProfile) => ai?.provider === 's3';
/** Azure Blob Storage: an account key, a SAS token or an Entra ID app (ADR-142). */
const azureBlob = (ai: AiProfile) => ai?.provider === 'azure_blob';

/** A database's connections hold its login, and may override its TLS. */
const isDatabase = (profile: AiProfile) => Boolean(profile?.engine);
/** A GraphQL API's connections may go through a Huxley Agent (ADR-162). */
const isGraphql = (profile: AiProfile) => Boolean(profile?.graphql);

/** A routed connection's opt-out of verified TLS (ADR-151). */
export const UNVERIFIED_TLS_SETTING = 'allow_unverified_tls_over_tunnel';

/** A routed GraphQL connection's opt-out of https (ADR-162). */
export const HTTP_OVER_TUNNEL_SETTING = 'allow_http_over_tunnel';

/** The connection's route setting (ADR-151, ADR-162). */
export const VIA_SETTING = 'via';

/** A connection's own CA bundle, PEM (ADR-143 databases, sc-418 GraphQL APIs). */
export const TLS_CA_SETTING = 'tls_ca';

/** A GraphQL connection trusts only its own CA, not the platform's roots too (sc-418). */
export const TLS_CA_ONLY_SETTING = 'tls_ca_only';

/** Whether a connection has its own CA bundle: shown as a badge. */
export function customCa(settings: Record<string, unknown> | null | undefined): boolean {
	const pem = settings?.[TLS_CA_SETTING];
	return typeof pem === 'string' && certificateCount(pem) > 0;
}

/** How many PEM certificates a bundle has. */
export function certificateCount(pem: string | null | undefined): number {
	return pem ? (pem.match(/-----BEGIN CERTIFICATE-----/g) ?? []).length : 0;
}

/** Whether a routed connection turns `setting` on. */
function routedWith(settings: Record<string, unknown> | null | undefined, setting: string) {
	if (!settings || typeof settings.via !== 'string' || !settings.via) return false;
	const value = settings[setting];
	return value === true || (typeof value === 'string' && value.trim().toLowerCase() === 'true');
}

/**
 * Whether a connection routes through a Huxley Agent with TLS that
 * doesn't verify the server: shown as a warning.
 */
export function unverifiedTunnel(settings: Record<string, unknown> | null | undefined): boolean {
	return routedWith(settings, UNVERIFIED_TLS_SETTING);
}

/**
 * Whether a GraphQL connection routes through a Huxley Agent over plain
 * `http`/`ws`: shown as a warning.
 */
export function httpTunnel(settings: Record<string, unknown> | null | undefined): boolean {
	return routedWith(settings, HTTP_OVER_TUNNEL_SETTING);
}

/** A device or site a connection can be routed through. */
export interface RouteChoice {
	value: string;
	label: string;
}

/**
 * The Route picker's options: directly, each device with tunnels, each
 * site with agents. A saved route that isn't among them (a device the
 * person can't see) stays as it is.
 */
export function routeOptions(
	devices: { deviceId: string; hostname: string; connected?: boolean }[],
	sites: { siteId: string; name: string }[],
	current: string
): RouteChoice[] {
	const options: RouteChoice[] = [
		{ value: '', label: 'Direct, from the Huxley server' },
		...devices.map((d) => ({
			value: `agent:${d.deviceId}`,
			label: `Agent: ${d.hostname}${d.connected === false ? ' (not connected)' : ''}`
		})),
		...sites.map((s) => ({ value: `site:${s.siteId}`, label: `Site: ${s.name}` }))
	];
	if (current && !options.some((o) => o.value === current)) {
		options.push({ value: current, label: current });
	}
	return options;
}

/** A GraphQL API connection's route through a Huxley Agent (ADR-162). */
export const GRAPHQL_ROUTE_FIELDS: ConnectionField[] = [
	{
		name: VIA_SETTING,
		label: 'Route',
		secret: false,
		hint: "Direct, or through a Huxley Agent on the client's network for an API Huxley can't reach. The URL is then the API as the agent reaches it, over https"
	},
	{
		name: HTTP_OVER_TUNNEL_SETTING,
		label: 'HTTP Over Tunnel',
		secret: false,
		hint: 'Optional: true lets a routed connection use http or ws, for a lab or legacy server. A compromised device on the path could then read the credentials'
	},
	{
		name: TLS_CA_SETTING,
		label: 'CA Certificate',
		secret: false,
		hint: "Optional PEM, for a server whose certificate is from your or the client's own CA. Trusted beside the public roots, direct or through an agent"
	},
	{
		name: TLS_CA_ONLY_SETTING,
		label: 'Trust Only This CA',
		secret: false
	}
];

/** Database connection settings beside the login (ADR-143). */
export const DATABASE_TLS_FIELDS: ConnectionField[] = [
	{
		name: 'tls_mode',
		label: 'TLS',
		secret: false,
		hint: 'Optional: verify, require or disable; overrides the database'
	},
	{
		name: TLS_CA_SETTING,
		label: 'CA Certificate',
		secret: false,
		hint: 'Optional PEM, for a server with its own CA'
	},
	{
		// ADR-151: through a Huxley Agent on the client's network.
		name: 'via',
		label: 'Route',
		secret: false,
		hint: "Optional, for a database on a client's network: agent:<device ID> or site:<site ID> to connect through a Huxley Agent there. Needs TLS set to verify"
	},
	{
		name: UNVERIFIED_TLS_SETTING,
		label: 'Unverified TLS Over Tunnel',
		secret: false,
		hint: "Optional: true lets a routed connection use TLS that doesn't verify the server. A compromised device on the path could then read the login"
	}
];

/** Signing in as the Huxley server's own cloud identity (ADR-155). */
const IDENTITY_FIELD: ConnectionField = {
	name: 'identity',
	label: 'Sign in as the server',
	secret: false,
	hint: "Optional: server, to use this Huxley server's AWS role or Azure managed identity instead of keys, if whoever runs Huxley allows it for your organization"
};

const ENTRA_FIELDS: ConnectionField[] = [
	{
		name: 'tenant',
		label: 'Tenant ID',
		secret: false,
		hint: 'For auth entra: the Entra directory (tenant) ID'
	},
	{
		name: 'authority',
		label: 'Sign-in host',
		secret: false,
		hint: 'Optional, for national clouds: e.g. https://login.microsoftonline.us'
	},
	IDENTITY_FIELD
];

/** An IAM role to assume with a database connection's AWS access key. */
const DATABASE_ROLE_FIELDS: ConnectionField[] = [
	{
		name: 'role_arn',
		label: 'Role ARN',
		secret: false,
		hint: 'Optional; an IAM role to assume with the key (STS AssumeRole)'
	},
	{
		name: 'external_id',
		label: 'External ID',
		secret: false,
		hint: "Optional; if the role's trust policy asks for one"
	}
];

/** The database user for token sign-ins (auth iam or entra). */
const DB_USER_FIELD: ConnectionField = {
	name: 'db_user',
	label: 'Database user',
	secret: false,
	hint: 'For auth iam or entra: the database user (Redis: the app’s object ID) to sign in as'
};

/** PostgreSQL's and MySQL's login fields: a password, RDS IAM or Entra. */
const SQL_FIELDS: ConnectionField[] = [
	{
		name: 'auth',
		label: 'Sign in with',
		secret: false,
		hint: 'Empty for a password; iam (Amazon RDS, Aurora) or entra (Azure)'
	},
	{
		name: 'username',
		label: 'User name, access key ID or client ID',
		secret: false,
		hint: "The database user for a password; the AWS access key ID for iam; the app's client ID for entra"
	},
	{
		name: 'password',
		label: 'Password or secret',
		secret: true,
		hint: 'For iam: the secret access key (secret:session-token for temporary keys)'
	},
	DB_USER_FIELD,
	...ENTRA_FIELDS,
	...DATABASE_ROLE_FIELDS,
	{
		name: 'region',
		label: 'AWS region',
		secret: false,
		hint: "For iam, when the host isn't an rds.amazonaws.com name"
	}
];

/** A SQL database's or Redis's login fields (ADR-143), by engine. */
const SERVER_FIELDS: Record<string, ConnectionField[]> = {
	postgres: SQL_FIELDS,
	mysql: SQL_FIELDS,
	mssql: [
		{
			name: 'auth',
			label: 'Sign in with',
			secret: false,
			hint: 'Empty for a SQL login; entra (Azure SQL)'
		},
		{
			name: 'username',
			label: 'User name or client ID',
			secret: false,
			hint: "The SQL login; the app's client ID for entra"
		},
		{ name: 'password', label: 'Password or client secret', secret: true },
		...ENTRA_FIELDS
	],
	redis: [
		{
			name: 'auth',
			label: 'Sign in with',
			secret: false,
			hint: 'Empty for a password; entra (Azure Cache for Redis)'
		},
		{
			name: 'username',
			label: 'User name or client ID',
			secret: false,
			hint: "The ACL user (default for a password only); the app's client ID for entra"
		},
		{ name: 'password', label: 'Password or client secret', secret: true },
		DB_USER_FIELD,
		...ENTRA_FIELDS
	]
};

/** A cloud store's login fields (ADR-143), by engine. */
const CLOUD_STORE_FIELDS: Record<string, ConnectionField[]> = {
	dynamodb: [
		{ name: 'username', label: 'Access Key ID', secret: false },
		{
			name: 'password',
			label: 'Secret Access Key',
			secret: true,
			hint: 'For temporary keys: secret:session-token'
		},
		...DATABASE_ROLE_FIELDS,
		IDENTITY_FIELD
	],
	cosmos: [
		{
			name: 'auth',
			label: 'Sign in with',
			secret: false,
			hint: 'key (the default) or entra'
		},
		{
			name: 'username',
			label: 'Account name or client ID',
			secret: false,
			hint: "The account (any text) for a key; the app's client ID for entra"
		},
		{ name: 'password', label: 'Account key or client secret', secret: true },
		...ENTRA_FIELDS
	],
	azure_tables: [
		{
			name: 'auth',
			label: 'Sign in with',
			secret: false,
			hint: 'key (the default), sas or entra'
		},
		{
			name: 'username',
			label: 'Account name or client ID',
			secret: false,
			hint: "The storage account for a key or SAS; the app's client ID for entra"
		},
		{ name: 'password', label: 'Account key, SAS token or client secret', secret: true },
		...ENTRA_FIELDS
	]
};

/** The settings a Bedrock connection may add: a role to assume. */
const ROLE_FIELDS: ConnectionField[] = [
	{
		name: 'role_arn',
		label: 'Role ARN',
		secret: false,
		hint: 'Optional; an IAM role to assume (STS AssumeRole)'
	},
	{
		name: 'external_id',
		label: 'External ID',
		secret: false,
		hint: "Optional; if the role's trust policy asks for one"
	}
];

/** What "no authentication" means for an integration. */
export function describeNoAuth(ai?: AiProfile): string {
	return awsKeys(ai) ? "This server's AWS role" : 'No authentication';
}

/** How an auth scheme reads to a person. */
export function describeAuth(scheme: AuthScheme, ai?: AiProfile): string {
	if (scheme.type === 'basic' && awsKeys(ai)) return 'AWS access key (Signature Version 4)';
	if (scheme.type === 'bearer' && awsKeys(ai)) return 'Amazon Bedrock API key';
	if (scheme.type === 'basic' && isDatabase(ai)) return 'Database login (user name and password)';
	if (scheme.type === 'basic' && s3Keys(ai)) return 'AWS access key (Signature Version 4)';
	if (azureBlob(ai)) {
		if (scheme.type === 'apiKey') return 'Account key (Shared Key)';
		if (scheme.type === 'bearer') return 'SAS token';
		if (scheme.type === 'oAuth2ClientCredentials') return 'Entra ID app (client credentials)';
	}
	switch (scheme.type) {
		case 'apiKey':
			return `API key in ${scheme.location} ${scheme.name}`;
		case 'basic':
			return 'Username and password (HTTP basic)';
		case 'bearer':
			return `Bearer token${scheme.format ? ` (${scheme.format})` : ''}`;
		case 'oAuth2ClientCredentials':
			return 'OAuth 2.0 client credentials';
		case 'oAuth2AuthorizationCode':
			return 'OAuth 2.0 sign-in (authorization code)';
		case 'openIdConnect':
			return 'OpenID Connect';
		case 'tokenExchange':
			return `Sign in for a token (${scheme.path})`;
	}
}

export interface ConnectionField {
	name: string;
	label: string;
	secret: boolean;
	hint?: string;
}

const FIELDS: Record<string, ConnectionField[]> = {
	apiKey: [{ name: 'key', label: 'API key', secret: true }],
	basic: [
		{ name: 'username', label: 'Username', secret: false },
		{ name: 'password', label: 'Password', secret: true }
	],
	bearer: [{ name: 'token', label: 'Token', secret: true }],
	oauth: [
		{ name: 'client_id', label: 'Client ID', secret: false },
		{ name: 'client_secret', label: 'Client secret', secret: true },
		{ name: 'scopes', label: 'Scopes', secret: false, hint: 'Separated by spaces' }
	]
};

/** What the form needs of an auth scheme. */
export interface SchemeShape {
	type: string;
	body?: Record<string, string>;
	headers?: Record<string, string>;
	secrets?: string[];
	optional?: string[];
	/** Headers sent with every call, each from a plain setting (`x-huxley-headers`). */
	extraHeaders?: Record<string, string>;
	/** Where Huxley registers itself as a client (ADR-141): then the
	 * client ID and secret are optional. */
	registrationUrl?: string | null;
	/** The provider takes Huxley's client ID metadata document (ADR-141):
	 * the client ID and secret are optional too. */
	clientIdMetadataDocument?: boolean;
}

/** A field's label from its name: `client_id` → `Client ID`. */
export function fieldLabel(name: string): string {
	const words = name.split('_').map((w) => (w === 'id' ? 'ID' : w));
	const text = words.join(' ');
	return text.charAt(0).toUpperCase() + text.slice(1);
}

/** The fields for an auth scheme: its kind's, then its extra headers' settings. */
export function fieldsFor(scheme: SchemeShape | undefined, ai?: AiProfile): ConnectionField[] {
	if (awsKeys(ai)) {
		if (!scheme) return [...ROLE_FIELDS];
		if (scheme.type === 'basic') {
			return [
				{ name: 'username', label: 'Access Key ID', secret: false },
				{ name: 'password', label: 'Secret Access Key', secret: true },
				...ROLE_FIELDS
			];
		}
		if (scheme.type === 'bearer') return [{ name: 'token', label: 'API Key', secret: true }];
	}
	if (isGraphql(ai)) {
		return [...(scheme ? schemeFields(scheme) : []), ...GRAPHQL_ROUTE_FIELDS];
	}
	if (!scheme) return [];
	if (scheme.type === 'basic' && isDatabase(ai)) {
		const engine = ai?.engine ?? '';
		if (CLOUD_STORE_FIELDS[engine]) {
			return [...CLOUD_STORE_FIELDS[engine], ...DATABASE_TLS_FIELDS];
		}
		if (SERVER_FIELDS[engine]) {
			return [...SERVER_FIELDS[engine], ...DATABASE_TLS_FIELDS];
		}
		return [
			{ name: 'username', label: 'User name', secret: false },
			{ name: 'password', label: 'Password', secret: true },
			...DATABASE_TLS_FIELDS
		];
	}
	if (scheme.type === 'basic' && s3Keys(ai)) {
		return [
			{ name: 'username', label: 'Access Key ID', secret: false },
			{ name: 'password', label: 'Secret Access Key', secret: true }
		];
	}
	if (azureBlob(ai) && scheme.type === 'apiKey') {
		return [{ name: 'key', label: 'Account Key', secret: true, hint: 'Base64, as Azure shows it' }];
	}
	if (azureBlob(ai) && scheme.type === 'bearer') {
		return [
			{ name: 'token', label: 'SAS Token', secret: true, hint: 'The query string, starting sv=' }
		];
	}
	return schemeFields(scheme);
}

/** A scheme's own fields: its kind's, then its extra headers' settings. */
function schemeFields(scheme: SchemeShape): ConnectionField[] {
	const fields = kindFields(scheme);
	for (const name of new Set(Object.values(scheme.extraHeaders ?? {}))) {
		if (!fields.some((f) => f.name === name)) {
			fields.push({ name, label: fieldLabel(name), secret: false });
		}
	}
	return fields;
}

function kindFields(scheme: SchemeShape): ConnectionField[] {
	const { type } = scheme;
	if (type === 'apiKey' || type === 'basic' || type === 'bearer') return [...FIELDS[type]];
	if (type === 'tokenExchange') {
		const names = [
			...new Set([...Object.values(scheme.body ?? {}), ...Object.values(scheme.headers ?? {})])
		];
		return names.map((name) => ({
			name,
			label: fieldLabel(name),
			secret: (scheme.secrets ?? []).includes(name),
			hint: (scheme.optional ?? []).includes(name) ? 'Optional' : undefined
		}));
	}
	if (
		scheme.type === 'oAuth2AuthorizationCode' &&
		(scheme.registrationUrl || scheme.clientIdMetadataDocument)
	) {
		const hint = scheme.registrationUrl
			? 'Optional; Huxley registers itself when you sign in'
			: 'Optional; Huxley signs in with its own client ID';
		return FIELDS.oauth.map((f) => (f.name === 'scopes' ? f : { ...f, hint }));
	}
	return [...FIELDS.oauth];
}

export interface ConnectionBody {
	name: string;
	key?: string | null;
	authScheme?: string | null;
	baseUrl?: string | null;
	serverVariables: Record<string, string>;
	settings: Record<string, string | string[]>;
	secrets: Record<string, string>;
	shared: boolean;
}

/**
 * A connection request from a form: `name`, `authScheme`, `baseUrl`,
 * `shared`, `var.<name>` for server variables, and `field.<name>` for
 * the scheme's fields.
 */
export function connectionFromForm(
	form: FormData,
	scheme: SchemeShape | undefined,
	profile?: AiProfile
): ConnectionBody {
	const text = (name: string) => {
		const value = form.get(name);
		return typeof value === 'string' ? value.trim() : '';
	};
	const serverVariables: Record<string, string> = {};
	for (const [name, value] of form.entries()) {
		if (name.startsWith('var.') && typeof value === 'string' && value.trim()) {
			serverVariables[name.slice(4)] = value.trim();
		}
	}
	const settings: Record<string, string | string[]> = {};
	const secrets: Record<string, string> = {};
	for (const field of fieldsFor(scheme, profile)) {
		const value = text(`field.${field.name}`);
		if (!value) continue;
		if (field.secret) secrets[field.name] = value;
		else if (field.name === 'scopes') settings.scopes = value.split(/\s+/);
		else settings[field.name] = value;
	}
	return {
		name: text('name'),
		key: text('key') || null,
		authScheme: text('authScheme') || null,
		baseUrl: text('baseUrl') || null,
		serverVariables,
		settings,
		secrets,
		shared: form.get('shared') === 'on'
	};
}
