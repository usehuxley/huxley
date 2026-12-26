import { execFileSync } from 'node:child_process';
import { createHash, generateKeyPairSync, randomUUID, sign } from 'node:crypto';
import { pageAs, signInApi, gotoHydrated, hydrated, reloadHydrated } from '@usehuxley/e2e';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { expect, request, test } from '@playwright/test';

// Full-stack: needs the API with a bootstrapped owner, HUXLEY_API_URL, and
// HUXLEY_AUTH__PUBLIC_URL=http://localhost:4173 (the SSO redirect address).
// A mock OpenID Connect provider runs in this process on 127.0.0.1.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const CLIENT_ID = 'huxley-e2e';
const CLIENT_SECRET = 'e2e-client-secret';
const DOMAIN = 'sso.example.com';
const dbUrl = process.env.HUXLEY_DATABASE__URL;

/** Runs SQL against the e2e database (like agents.svelte.e2e.ts). */
function sql(query: string): string {
	return execFileSync('psql', [dbUrl ?? '', '-v', 'ON_ERROR_STOP=1', '-qAt', '-c', query], {
		encoding: 'utf8'
	});
}

const b64url = (data: Buffer | string) => Buffer.from(data).toString('base64url');

/**
 * A minimal OIDC provider that approves everyone as `user`, reporting a
 * multi-factor sign-in unless `mfa` is false. With `authTime` false it
 * never says when the user signed in (no `auth_time`), like a provider that
 * ignores `max_age`.
 */
function startMockIdp(
	user: { sub: string; email: string; groups: string[] },
	mfa = true,
	{ authTime = true }: { authTime?: boolean } = {}
) {
	const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
	const jwk = { ...publicKey.export({ format: 'jwk' }), kid: 'e2e', alg: 'RS256', use: 'sig' };
	const codes = new Map<string, { nonce: string; challenge: string; fresh: boolean }>();
	/** Each authorization request's query, in order. */
	const requests: URLSearchParams[] = [];
	let issuer = '';

	const server: Server = createServer((req, res) => {
		const url = new URL(req.url ?? '/', issuer);
		const json = (status: number, body: unknown) => {
			res.writeHead(status, { 'content-type': 'application/json' });
			res.end(JSON.stringify(body));
		};
		if (url.pathname === '/.well-known/openid-configuration') {
			return json(200, {
				issuer,
				authorization_endpoint: `${issuer}/authorize`,
				token_endpoint: `${issuer}/token`,
				jwks_uri: `${issuer}/jwks`,
				response_types_supported: ['code'],
				subject_types_supported: ['public'],
				id_token_signing_alg_values_supported: ['RS256']
			});
		}
		if (url.pathname === '/jwks') return json(200, { keys: [jwk] });
		if (url.pathname === '/authorize') {
			// The user "approves" immediately.
			const code = randomUUID();
			requests.push(url.searchParams);
			// Like a real provider with its own session: it only asks for the
			// sign-in again (a fresh auth_time) when told to.
			codes.set(code, {
				fresh: url.searchParams.get('prompt') === 'login',
				nonce: url.searchParams.get('nonce') ?? '',
				challenge: url.searchParams.get('code_challenge') ?? ''
			});
			const back = new URL(url.searchParams.get('redirect_uri') ?? '');
			back.searchParams.set('code', code);
			back.searchParams.set('state', url.searchParams.get('state') ?? '');
			res.writeHead(302, { location: back.toString() });
			return res.end();
		}
		if (url.pathname === '/token' && req.method === 'POST') {
			let body = '';
			req.on('data', (chunk: Buffer) => (body += chunk.toString()));
			req.on('end', () => {
				const form = new URLSearchParams(body);
				const basic = `Basic ${Buffer.from(`${CLIENT_ID}:${CLIENT_SECRET}`).toString('base64')}`;
				if (req.headers.authorization !== basic) return json(401, { error: 'invalid_client' });
				const pending = codes.get(form.get('code') ?? '');
				codes.delete(form.get('code') ?? '');
				const verifier = form.get('code_verifier') ?? '';
				if (
					!pending ||
					b64url(createHash('sha256').update(verifier).digest()) !== pending.challenge
				) {
					return json(400, { error: 'invalid_grant' });
				}
				const now = Math.floor(Date.now() / 1000);
				const header = b64url(JSON.stringify({ alg: 'RS256', kid: 'e2e', typ: 'JWT' }));
				const payload = b64url(
					JSON.stringify({
						iss: issuer,
						aud: CLIENT_ID,
						sub: user.sub,
						email: user.email,
						email_verified: true,
						name: 'Sam Sso',
						groups: user.groups,
						amr: mfa ? ['pwd', 'mfa'] : ['pwd'],
						nonce: pending.nonce,
						auth_time: authTime ? (pending.fresh ? now : now - 3600) : undefined,
						iat: now,
						exp: now + 300
					})
				);
				const signature = b64url(sign('sha256', Buffer.from(`${header}.${payload}`), privateKey));
				json(200, {
					access_token: 'opaque',
					token_type: 'Bearer',
					expires_in: 300,
					id_token: `${header}.${payload}.${signature}`
				});
			});
			return;
		}
		json(404, { error: 'not_found' });
	});

	return new Promise<{ issuer: string; requests: URLSearchParams[]; close: () => void }>((done) => {
		server.listen(0, '127.0.0.1', () => {
			issuer = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
			done({ issuer, requests, close: () => server.close() });
		});
	});
}

test.describe('single sign-on', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL with a running API'
	);

	test('signing in with an OIDC provider creates the user and maps their roles', async ({
		page
	}) => {
		const suffix = Date.now().toString(36);
		const email = `sam-${suffix}@${DOMAIN}`;
		const idp = await startMockIdp({ sub: `sam-${suffix}`, email, groups: ['huxley-readers'] });

		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		expect((await signInApi(api, ownerEmail, ownerPassword)).ok()).toBe(true);
		const roles = (await (await api.get('/api/v1/roles')).json()) as { id: string; key: string }[];
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const created = await api.post('/api/v1/security/sso/providers', {
			data: {
				key: `mock-${suffix}`,
				name: `Mock ${suffix}`,
				preset: 'generic',
				issuerUrl: idp.issuer,
				clientId: CLIENT_ID,
				clientSecret: CLIENT_SECRET,
				allowedDomains: [DOMAIN],
				jitProvisioning: true,
				roleClaim: 'groups'
			}
		});
		expect(created.status()).toBe(201);
		const provider = (await created.json()) as { id: string };
		const mapped = await api.put(`/api/v1/security/sso/providers/${provider.id}/role-mappings`, {
			data: [
				{
					claimValue: 'huxley-readers',
					roleId: roles.find((r) => r.key === 'read_only')!.id,
					orgId: orgs.find((o) => o.parentId === null)!.id,
					inherit: true
				}
			]
		});
		expect(mapped.status()).toBe(204);

		try {
			// Start from a page that needs Users access: the mapped Read-only
			// role grants it, and sign-in returns there.
			await gotoHydrated(page, '/settings/users');
			await expect(page).toHaveURL(/\/login\?next=%2Fsettings%2Fusers$/);
			await page.getByRole('link', { name: `Sign in with Mock ${suffix}` }).click();
			await expect(page).toHaveURL(/\/settings\/users$/);
			await expect(page.getByText(email)).toBeVisible();
		} finally {
			await api.delete(`/api/v1/security/sso/providers/${provider.id}`);
			await api.dispose();
			idp.close();
		}
	});

	for (const stale of [false, true]) {
		test(
			stale
				? 'a single sign-on over 5 minutes old must sign in again to add the passkey'
				: 'a sign-in the MFA policy covers opens the passkey setup wizard, with no password',
			async ({ page }) => {
				test.skip(
					stale && !dbUrl,
					'set HUXLEY_DATABASE__URL (the session is aged in the database)'
				);
				const suffix = `${Date.now().toString(36)}${stale ? 's' : ''}`;
				const email = `pat-${suffix}@${DOMAIN}`;
				// The provider doesn't report MFA, and the user's role requires it.
				const idp = await startMockIdp(
					{ sub: `pat-${suffix}`, email, groups: ['huxley-mfa'] },
					false
				);
				const api = await request.newContext({
					baseURL: apiUrl,
					extraHTTPHeaders: { 'x-requested-with': 'huxley' }
				});
				expect((await signInApi(api, ownerEmail, ownerPassword)).ok()).toBe(true);
				const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
					id: string;
					parentId: string | null;
				}[];
				const role = (await (
					await api.post('/api/v1/roles', {
						data: { name: `MFA ${suffix}`, description: 'sso e2e', permissions: ['org:read'] }
					})
				).json()) as { id: string };
				const required = await api.put(`/api/v1/security/mfa-policy/roles/${role.id}`, {
					data: { required: true }
				});
				expect(required.status()).toBe(204);
				const created = await api.post('/api/v1/security/sso/providers', {
					data: {
						key: `mfa-${suffix}`,
						name: `Mfa ${suffix}`,
						preset: 'generic',
						issuerUrl: idp.issuer,
						clientId: CLIENT_ID,
						clientSecret: CLIENT_SECRET,
						allowedDomains: [DOMAIN],
						jitProvisioning: true,
						roleClaim: 'groups'
					}
				});
				expect(created.status()).toBe(201);
				const provider = (await created.json()) as { id: string };
				const mapped = await api.put(
					`/api/v1/security/sso/providers/${provider.id}/role-mappings`,
					{
						data: [
							{
								claimValue: 'huxley-mfa',
								roleId: role.id,
								orgId: orgs.find((o) => o.parentId === null)!.id,
								inherit: true
							}
						]
					}
				);
				expect(mapped.status()).toBe(204);

				try {
					const cdp = await page.context().newCDPSession(page);
					await cdp.send('WebAuthn.enable');
					await cdp.send('WebAuthn.addVirtualAuthenticator', {
						options: {
							protocol: 'ctap2',
							transport: 'internal',
							hasResidentKey: true,
							hasUserVerification: true,
							isUserVerified: true,
							automaticPresenceSimulation: true
						}
					});
					await gotoHydrated(page, '/login');
					await page.getByRole('link', { name: `Sign in with Mfa ${suffix}` }).click();
					await expect(page).toHaveURL(/\/passkey-setup$/);
					// Back from the provider: a full page load.
					await hydrated(page);
					await expect(page.getByText('your single sign-on didn’t provide one')).toBeVisible();
					await page.getByRole('button', { name: 'Get Started' }).click();
					// The sign-in a moment ago stands in for a password.
					await expect(page.locator('#passkeyName')).toBeVisible();
					await expect(page.locator('#passkeyPassword')).toHaveCount(0);
					if (stale) {
						// Six minutes later, the provider must confirm it's them.
						sql(
							`UPDATE sessions SET created_at = created_at - interval '6 minutes' ` +
								`WHERE user_id = (SELECT id FROM users WHERE email = '${email}')`
						);
						await page.getByRole('button', { name: 'Create Passkey' }).click();
						await expect(
							page.getByRole('heading', { name: 'Sign In Again to Continue' })
						).toBeVisible();
						const before = idp.requests.length;
						await page.getByRole('link', { name: 'Sign In Again' }).click();
						await expect(page).toHaveURL(/\/passkey-setup\?next=%2F&sign_in_again=1$/);
						// Back from the provider: a full page load.
						await hydrated(page);
						expect(idp.requests.length).toBe(before + 1);
						expect(idp.requests.at(-1)!.get('prompt')).toBe('login');
						expect(idp.requests.at(-1)!.get('max_age')).toBe('0');
						await expect(page.getByText('You’re signed in again')).toBeVisible();
						await expect(page.locator('#passkeyPassword')).toHaveCount(0);
					} else {
						// The first sign-in doesn't force one.
						expect(idp.requests.at(-1)!.get('prompt')).toBeNull();
					}
					await page.getByRole('button', { name: 'Create Passkey' }).click();
					await expect(page.getByRole('heading', { name: 'Your Passkey Is Ready' })).toBeVisible();
					await page.getByRole('link', { name: /^Continue to / }).click();
					await expect(page.getByRole('button', { name: /^Your account/ })).toBeVisible();
				} finally {
					await api.delete(`/api/v1/security/sso/providers/${provider.id}`);
					await api.put(`/api/v1/security/mfa-policy/roles/${role.id}`, {
						data: { required: false }
					});
					await api.dispose();
					idp.close();
				}
			}
		);
	}

	for (const authTime of [true, false]) {
		test(
			authTime
				? 'signing in again from the profile replaces the session and adds the passkey'
				: 'a provider that sends no auth_time is named when signing in again fails',
			async ({ page }) => {
				test.skip(!dbUrl, 'set HUXLEY_DATABASE__URL (the session is aged in the database)');
				const suffix = `${Date.now().toString(36)}${authTime ? 'p' : 'n'}`;
				const email = `kai-${suffix}@${DOMAIN}`;
				const idp = await startMockIdp(
					{ sub: `kai-${suffix}`, email, groups: ['huxley-readers'] },
					true,
					{ authTime }
				);
				const api = await request.newContext({
					baseURL: apiUrl,
					extraHTTPHeaders: { 'x-requested-with': 'huxley' }
				});
				expect((await signInApi(api, ownerEmail, ownerPassword)).ok()).toBe(true);
				const roles = (await (await api.get('/api/v1/roles')).json()) as {
					id: string;
					key: string;
				}[];
				const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
					id: string;
					parentId: string | null;
				}[];
				const created = await api.post('/api/v1/security/sso/providers', {
					data: {
						key: `again-${suffix}`,
						name: `Again ${suffix}`,
						preset: 'generic',
						issuerUrl: idp.issuer,
						clientId: CLIENT_ID,
						clientSecret: CLIENT_SECRET,
						allowedDomains: [DOMAIN],
						jitProvisioning: true,
						roleClaim: 'groups'
					}
				});
				expect(created.status()).toBe(201);
				const provider = (await created.json()) as { id: string };
				const mapped = await api.put(
					`/api/v1/security/sso/providers/${provider.id}/role-mappings`,
					{
						data: [
							{
								claimValue: 'huxley-readers',
								roleId: roles.find((r) => r.key === 'read_only')!.id,
								orgId: orgs.find((o) => o.parentId === null)!.id,
								inherit: true
							}
						]
					}
				);
				expect(mapped.status()).toBe(204);
				const userId = `(SELECT id FROM users WHERE email = '${email}')`;
				const activeSessions = () =>
					sql(
						`SELECT id FROM sessions WHERE user_id = ${userId} AND revoked_at IS NULL ORDER BY created_at`
					)
						.trim()
						.split('\n')
						.filter(Boolean);

				try {
					const cdp = await page.context().newCDPSession(page);
					await cdp.send('WebAuthn.enable');
					await cdp.send('WebAuthn.addVirtualAuthenticator', {
						options: {
							protocol: 'ctap2',
							transport: 'internal',
							hasResidentKey: true,
							hasUserVerification: true,
							isUserVerified: true,
							automaticPresenceSimulation: true
						}
					});
					await gotoHydrated(page, '/login?next=%2Fprofile');
					await page.getByRole('link', { name: `Sign in with Again ${suffix}` }).click();
					await expect(page).toHaveURL(/\/profile$/);
					// Another device, signed in as the same person.
					const other = await page
						.context()
						.browser()!
						.newContext({ baseURL: new URL(page.url()).origin });
					const otherPage = await other.newPage();
					await gotoHydrated(otherPage, '/login?next=%2Fprofile');
					await otherPage.getByRole('link', { name: `Sign in with Again ${suffix}` }).click();
					await expect(otherPage).toHaveURL(/\/profile$/);
					const [first, second] = activeSessions();
					expect(second).toBeTruthy();

					// Six minutes later, adding a passkey needs a fresh sign-in.
					sql(
						`UPDATE sessions SET created_at = created_at - interval '6 minutes' WHERE user_id = ${userId}`
					);
					await page.locator('#passkeyName').fill('Laptop');
					await page.getByRole('button', { name: 'Add a Passkey' }).click();
					await expect(page.getByRole('alert')).toContainText(
						'needs a sign-in from the last 5 minutes'
					);
					const before = idp.requests.length;
					await page.getByRole('link', { name: 'Sign In Again' }).click();
					expect(idp.requests.length).toBe(before + 1);
					expect(idp.requests.at(-1)!.get('prompt')).toBe('login');
					expect(idp.requests.at(-1)!.get('max_age')).toBe('0');

					if (!authTime) {
						// It can never work: say which provider, and what it needs.
						await expect(page).toHaveURL(/\/profile\?sign_in_again=no-auth-time$/);
						await expect(page.getByRole('alert')).toContainText(
							`Again ${suffix} didn't say when you signed in`
						);
						await expect(page.getByRole('alert')).toContainText('auth_time');
						// Still signed in, on the same sessions.
						expect(activeSessions()).toEqual([first, second]);
						await other.close();

						// The provider's page now warns administrators (sc-299).
						const admin = await pageAs(page.context().browser()!);
						await gotoHydrated(admin, `/settings/sso/${provider.id}`);
						await expect(admin.getByRole('status', { name: 'auth_time' })).toContainText(
							`Sign In Again doesn’t work with Again ${suffix}`
						);
						// They give Kai a one-time passkey grant from there (sc-309):
						// the warning lists who signs in only with it.
						const kai = sql(`SELECT id FROM users WHERE email = '${email}'`).trim();
						const people = admin.getByRole('list', {
							name: `People who sign in only with Again ${suffix}`
						});
						const row = people.getByRole('listitem').filter({ hasText: email });
						admin.once('dialog', (d) => void d.accept());
						await row.getByRole('button', { name: /^Give .+ a Passkey Grant$/ }).click();
						await expect(row).toContainText('Grant waiting until');
						await gotoHydrated(admin, `/settings/users/${kai}`);
						await expect(admin.getByTestId('grant-waiting')).toContainText('Waiting until');
						await admin.context().close();

						// Only a sign-in after the grant can use it.
						await page.locator('#passkeyName').fill('Laptop');
						await page.getByRole('button', { name: 'Add a Passkey' }).click();
						await expect(page.getByRole('alert')).toContainText('Sign out, sign in');
						await page.context().clearCookies({ name: 'hx_session' });
						await gotoHydrated(page, '/login?next=%2Fprofile');
						await page.getByRole('link', { name: `Sign in with Again ${suffix}` }).click();
						await expect(page).toHaveURL(/\/profile$/);
						// Older than 5 minutes (still after the grant): the grant lets it.
						sql(
							`UPDATE passkey_grants SET created_at = created_at - interval '10 minutes' WHERE user_id = ${userId}`
						);
						sql(
							`UPDATE sessions SET created_at = created_at - interval '6 minutes' WHERE user_id = ${userId} AND revoked_at IS NULL`
						);
						await page.locator('#passkeyName').fill('Laptop');
						await page.getByRole('button', { name: 'Add a Passkey' }).click();
						await expect(page.getByText('Laptop', { exact: true })).toBeVisible();
						expect(
							sql(`SELECT used_at IS NOT NULL FROM passkey_grants WHERE user_id = ${userId}`).trim()
						).toBe('t');
						return;
					}

					// Back on the profile, with a new session in place of the old one;
					// the other device's stays.
					await expect(page).toHaveURL(/\/profile\?sign_in_again=1$/);
					await expect(page.getByText("You're signed in again")).toBeVisible();
					const after = activeSessions();
					expect(after).toHaveLength(2);
					expect(after).toContain(second);
					expect(after).not.toContain(first);
					expect(
						sql(`SELECT revoked_at IS NOT NULL FROM sessions WHERE id = '${first}'`).trim()
					).toBe('t');
					await reloadHydrated(otherPage);
					await expect(otherPage).toHaveURL(/\/profile$/);
					await other.close();

					await page.locator('#passkeyName').fill('Laptop');
					await expect(page.locator('#passkeyPassword')).toHaveValue('');
					await page.getByRole('button', { name: 'Add a Passkey' }).click();
					await expect(page.getByText('Laptop', { exact: true })).toBeVisible();
				} finally {
					await api.delete(`/api/v1/security/sso/providers/${provider.id}`);
					await api.dispose();
					idp.close();
				}
			}
		);
	}

	test('a callback that did not start in this browser is refused', async ({ page }) => {
		await gotoHydrated(page, '/login/oidc/callback?code=x&state=hxo_forged');
		await expect(page).toHaveURL(/\/login\?sso_error=failed$/);
		await expect(page.getByRole('alert')).toHaveText(
			"Single sign-on couldn't be completed. Try again."
		);
	});
});
