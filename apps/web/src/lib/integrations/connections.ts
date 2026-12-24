/**
 * The fields a connection asks for, per auth kind. Mirrors
 * `huxley_integrations::connections::fields`.
 */
import type { components } from '@usehuxley/api-client';

type AuthScheme = components['schemas']['AuthScheme'];

/** What an AI provider or storage integration says it is
 * (`definition.ai ?? definition.storage`), if it is one. */
type AiProfile = { provider?: string } | null | undefined;

/** Amazon Bedrock and S3 connections hold an AWS access key in basic auth's fields. */
const awsKeys = (ai: AiProfile) => ai?.provider === 'bedrock' || ai?.provider === 's3';
/** Azure Blob Storage: an account key, a SAS token or an Entra ID app (ADR-142). */
const azureBlob = (ai: AiProfile) => ai?.provider === 'azure_blob';

/** How an auth scheme reads to a person. */
export function describeAuth(scheme: AuthScheme, ai?: AiProfile): string {
	if (scheme.type === 'basic' && awsKeys(ai)) return 'AWS access key (Signature Version 4)';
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
	if (!scheme) return [];
	if (scheme.type === 'basic' && awsKeys(ai)) {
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
	scheme: SchemeShape | undefined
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
	for (const field of fieldsFor(scheme)) {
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
