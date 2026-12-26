import { webcrypto } from 'node:crypto';
import { expect, request, test, type APIRequestContext } from '@playwright/test';
import { signInApi } from '@usehuxley/e2e';

// Secret links (sc-319, ADR-148), full stack: a link made through the API
// with a payload encrypted as the browser does opens once on the portal,
// without signing in, after a click; then it's gone. Needs the API's
// portal URL set to this preview server.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

const b64 = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64');
const b64url = (bytes: Uint8Array) => Buffer.from(bytes).toString('base64url');

/** Encrypts `text` like packages/ui/src/secret-links.ts: `{ payload, key }`. */
async function encrypt(text: string): Promise<{ payload: string; key: string }> {
	const raw = webcrypto.getRandomValues(new Uint8Array(32));
	const nonce = webcrypto.getRandomValues(new Uint8Array(12));
	const key = await webcrypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt']);
	const sealed = new Uint8Array(
		await webcrypto.subtle.encrypt(
			{ name: 'AES-GCM', iv: nonce },
			key,
			new TextEncoder().encode(JSON.stringify({ v: 1, text }))
		)
	);
	const out = new Uint8Array(12 + sealed.length);
	out.set(nonce);
	out.set(sealed, 12);
	return { payload: b64(out), key: b64url(raw) };
}

async function json<T>(res: ReturnType<APIRequestContext['get']>, status = 200): Promise<T> {
	const r = await res;
	expect(r.status(), await r.text()).toBe(status);
	return (await r.json()) as T;
}

test.describe('secret links', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a link opens once, after a click, and is then gone', async ({ page, baseURL }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['crm', 'secret_links']) {
			await json(api.put(`/api/v1/modules/${module}`, { data: { enabled: true } }));
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: {
					parentId: orgs.find((o) => o.parentId === null)!.id,
					kind: 'client',
					name: `Links ${stamp}`
				}
			}),
			201
		);
		const secret = `pw-${stamp}`;
		const { payload, key } = await encrypt(secret);
		const made = await json<{ url: string }>(
			api.post('/api/v1/secret-links', {
				data: { orgId: client.id, payload, label: `E2E ${stamp}`, retrievalStep: true }
			}),
			201
		);
		const path = new URL(made.url).pathname;
		expect(path).toMatch(/^\/s\/hxl_/);

		await page.goto(`${baseURL}${path}#${key}`);
		await expect(page.getByRole('heading', { name: /A Secret from/ })).toBeVisible();
		// The key is taken out of the address bar.
		await expect.poll(() => new URL(page.url()).hash).toBe('');
		await expect(page.getByTestId('secret-text')).toHaveCount(0);
		await page.getByRole('button', { name: 'Show the Secret' }).click();
		await expect(page.getByTestId('secret-text')).toHaveText(secret);
		await expect(page.getByText('This link is now used up')).toBeVisible();

		// Loaded again (the address no longer has the key, so this isn't a
		// hash change): the link is used up.
		await page.reload();
		await expect(page.getByText(/expired or was already used/)).toBeVisible();
		await api.dispose();
	});
});
