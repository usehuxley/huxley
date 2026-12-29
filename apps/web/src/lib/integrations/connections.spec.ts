import { describe, expect, it } from 'vitest';
import {
	certificateCount,
	connectionFromForm,
	customCa,
	fieldsFor,
	httpTunnel,
	profileOf,
	routeOptions,
	unverifiedTunnel
} from './connections.ts';
import { credentialsFor, needsDbUser, takesRole } from './databases.ts';

describe('connections', () => {
	it('asks for the fields each auth kind needs', () => {
		expect(fieldsFor({ type: 'basic' }).map((f) => f.name)).toEqual(['username', 'password']);
		expect(fieldsFor({ type: 'oAuth2ClientCredentials' }).map((f) => f.name)).toContain(
			'client_secret'
		);
		expect(fieldsFor(undefined)).toEqual([]);
	});

	it('marks the client optional when Huxley can register itself', () => {
		const scheme = { type: 'oAuth2AuthorizationCode', registrationUrl: 'https://a/register' };
		const fields = fieldsFor(scheme);
		expect(fields.find((f) => f.name === 'client_id')?.hint).toMatch(/registers itself/);
		expect(fields.find((f) => f.name === 'scopes')?.hint).toBe('Separated by spaces');
		expect(fieldsFor({ type: 'oAuth2AuthorizationCode' })[0].hint).toBeUndefined();
		const documents = { type: 'oAuth2AuthorizationCode', clientIdMetadataDocument: true };
		expect(fieldsFor(documents).find((f) => f.name === 'client_id')?.hint).toMatch(/own client ID/);
	});

	it('asks databases for token sign-in settings (sc-331)', () => {
		const names = (engine: string) => fieldsFor({ type: 'basic' }, { engine }).map((f) => f.name);
		expect(names('postgres')).toEqual(
			expect.arrayContaining(['auth', 'db_user', 'tenant', 'role_arn', 'region', 'tls_mode'])
		);
		expect(names('mssql')).toContain('tenant');
		expect(names('mssql')).not.toContain('db_user');
		expect(names('redis')).toContain('db_user');
		expect(names('dynamodb')).toEqual(expect.arrayContaining(['role_arn', 'identity']));
		expect(names('cosmos')).toContain('identity');
		expect(names('mongodb')).toEqual([
			'username',
			'password',
			'tls_mode',
			'tls_ca',
			'via',
			'allow_unverified_tls_over_tunnel'
		]);
		expect(credentialsFor('mysql').map((c) => c.value)).toEqual(['key', 'iam', 'entra']);
		expect(needsDbUser('postgres', 'entra') && !needsDbUser('mssql', 'entra')).toBe(true);
		expect(takesRole('postgres', 'iam') && !takesRole('postgres', 'entra')).toBe(true);
	});

	it('asks Amazon Bedrock for an AWS access key', () => {
		const bedrock = { provider: 'bedrock' };
		expect(fieldsFor({ type: 'basic' }, bedrock).map((f) => [f.name, f.label])).toEqual([
			['username', 'Access Key ID'],
			['password', 'Secret Access Key'],
			['role_arn', 'Role ARN'],
			['external_id', 'External ID']
		]);
		expect(fieldsFor({ type: 'basic' }, { provider: 'openai' })[0].label).toBe('Username');
		// A Bedrock API key, or the server's own role (with a role to assume).
		expect(fieldsFor({ type: 'bearer' }, bedrock)).toEqual([
			{ name: 'token', label: 'API Key', secret: true }
		]);
		expect(fieldsFor(undefined, bedrock).map((f) => f.name)).toEqual(['role_arn', 'external_id']);
		const form = new FormData();
		form.set('name', 'AWS');
		form.set('field.role_arn', 'arn:aws:iam::123456789012:role/r');
		expect(connectionFromForm(form, undefined, bedrock).settings).toEqual({
			role_arn: 'arn:aws:iam::123456789012:role/r'
		});
	});

	it('adds the settings a scheme sends as headers', () => {
		const scheme = { type: 'basic', extraHeaders: { clientId: 'client_id' } };
		expect(fieldsFor(scheme)).toEqual([
			{ name: 'username', label: 'Username', secret: false },
			{ name: 'password', label: 'Password', secret: true },
			{ name: 'client_id', label: 'Client ID', secret: false }
		]);
		// The basic fields themselves are left as they were.
		expect(fieldsFor({ type: 'basic' })).toHaveLength(2);
	});

	it('asks a token exchange for the fields it fills, secrets and optional ones marked', () => {
		const scheme = {
			type: 'tokenExchange',
			body: { username: 'username', password: 'password', TwoFactorPasscode: 'two_factor_code' },
			headers: { clientID: 'client_id' },
			secrets: ['password'],
			optional: ['two_factor_code']
		};
		expect(fieldsFor(scheme)).toEqual([
			{ name: 'username', label: 'Username', secret: false, hint: undefined },
			{ name: 'password', label: 'Password', secret: true, hint: undefined },
			{ name: 'two_factor_code', label: 'Two factor code', secret: false, hint: 'Optional' },
			{ name: 'client_id', label: 'Client ID', secret: false, hint: undefined }
		]);
	});

	it('builds a request from a form, splitting settings from secrets', () => {
		const form = new FormData();
		form.set('name', ' Billing ');
		form.set('authScheme', 'oauth');
		form.set('var.tenant', 'contoso');
		form.set('var.region', '');
		form.set('field.client_id', 'app');
		form.set('field.client_secret', 's3cret');
		form.set('field.scopes', 'read  write');
		form.set('shared', 'on');
		expect(connectionFromForm(form, { type: 'oAuth2ClientCredentials' })).toEqual({
			name: 'Billing',
			key: null,
			authScheme: 'oauth',
			baseUrl: null,
			serverVariables: { tenant: 'contoso' },
			settings: { client_id: 'app', scopes: ['read', 'write'] },
			secrets: { client_secret: 's3cret' },
			shared: true
		});
	});
	it('warns of a routed connection without verified TLS', () => {
		expect(unverifiedTunnel({ via: 'agent:x', allow_unverified_tls_over_tunnel: true })).toBe(true);
		expect(unverifiedTunnel({ via: 'agent:x', allow_unverified_tls_over_tunnel: 'true' })).toBe(
			true
		);
		expect(unverifiedTunnel({ allow_unverified_tls_over_tunnel: true })).toBe(false);
		expect(unverifiedTunnel({ via: 'site:y' })).toBe(false);
	});

	it('routes GraphQL API connections through an agent (ADR-162)', () => {
		const graphql = profileOf({ sourceFormat: 'graphql' });
		expect(graphql).toEqual({ graphql: true });
		expect(fieldsFor({ type: 'bearer' }, graphql).map((f) => f.name)).toEqual([
			'token',
			'via',
			'allow_http_over_tunnel',
			'tls_ca',
			'tls_ca_only'
		]);
		// With no authentication, only the route and the CA.
		expect(fieldsFor(undefined, graphql).map((f) => f.name)).toEqual([
			'via',
			'allow_http_over_tunnel',
			'tls_ca',
			'tls_ca_only'
		]);
		// Not for OpenAPI integrations.
		expect(fieldsFor({ type: 'bearer' }, profileOf({})).map((f) => f.name)).toEqual(['token']);
		const form = new FormData();
		form.set('name', 'LAN');
		form.set('authScheme', 'token');
		form.set('field.token', 't');
		form.set('field.via', 'agent:d1');
		expect(connectionFromForm(form, { type: 'bearer' }, graphql).settings).toEqual({
			via: 'agent:d1'
		});
		// A private CA (sc-418), and only it.
		const pem = '-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----';
		form.set('field.tls_ca', `  ${pem}\n`);
		form.set('field.tls_ca_only', 'true');
		expect(connectionFromForm(form, { type: 'bearer' }, graphql).settings).toEqual({
			via: 'agent:d1',
			tls_ca: pem,
			tls_ca_only: 'true'
		});
		expect(certificateCount(`${pem}\n${pem}`)).toBe(2);
		expect(certificateCount('')).toBe(0);
		expect(customCa({ tls_ca: pem }) && !customCa({ tls_ca: '' }) && !customCa(null)).toBe(true);
		expect(httpTunnel({ via: 'agent:d1', allow_http_over_tunnel: 'true' })).toBe(true);
		expect(httpTunnel({ allow_http_over_tunnel: true })).toBe(false);
	});

	it('offers direct, devices with tunnels and sites as routes', () => {
		const options = routeOptions(
			[
				{ deviceId: 'd1', hostname: 'gw-1', connected: true },
				{ deviceId: 'd2', hostname: 'gw-2', connected: false }
			],
			[{ siteId: 's1', name: 'Head Office' }],
			''
		);
		expect(options.map((o) => [o.value, o.label])).toEqual([
			['', 'Direct, from the Huxley server'],
			['agent:d1', 'Agent: gw-1'],
			['agent:d2', 'Agent: gw-2 (not connected)'],
			['site:s1', 'Site: Head Office']
		]);
		// A saved route the person can't see stays as it is.
		expect(routeOptions([], [], 'agent:x').at(-1)).toEqual({ value: 'agent:x', label: 'agent:x' });
	});
});
