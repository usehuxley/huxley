import { expect, request, test, type APIRequestContext, type Page } from '@playwright/test';
import { portalLinkIn, signInApi, reloadHydrated } from '@usehuxley/e2e';

// Full-stack with real email: a client's own portal theme recolours the
// portal for its contacts, and without one they get their MSP's. Everything
// is on organizations this test creates, so other tests never see it.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const mailpit = process.env.MAILPIT_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function linkIn(to: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 50; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			if (messages.length > 0) {
				const message = (await (await api.get(`/api/v1/message/${messages[0].ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(/https?:\/\/\S+\/auth\/link\?token=\S+/);
				if (match) return match[0];
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function created(api: APIRequestContext, path: string, data: object): Promise<string> {
	const res = await api.post(path, { data });
	expect(res.status(), await res.text()).toBe(201);
	return ((await res.json()) as { id: string }).id;
}

async function setTheme(api: APIRequestContext, org: string, theme: object | null) {
	const uri = `/api/v1/orgs/${org}/settings/branding.portal_theme`;
	const res = theme
		? await api.put(uri, { data: { value: JSON.stringify(theme) } })
		: await api.delete(uri);
	expect(res.status(), await res.text()).toBe(204);
}

/** A custom property's value on <html>. */
async function token(page: Page, name: string): Promise<string> {
	return page.evaluate(
		(n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(),
		name
	);
}

test.describe('portal themes', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl || !mailpit,
		'set E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL and MAILPIT_URL'
	);
	test.skip(preset === 'automation', 'the portal is off in this run');

	test('a client’s portal theme, falling back to its MSP’s', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		// An MSP of its own, with a client under it.
		const msp = await created(api, '/api/v1/orgs', {
			parentId: root,
			kind: 'provider',
			name: `Theme MSP ${stamp}`
		});
		const client = await created(api, '/api/v1/orgs', {
			parentId: msp,
			kind: 'client',
			name: `Theme Client ${stamp}`
		});
		await setTheme(api, msp, { light: { accent: '#5c940d' }, dark: { accent: '#5c940d' } });
		await setTheme(api, client, {
			light: { accent: '#b02a37', bg: '#fdf6e3' },
			dark: { accent: '#ffc9c9', bg: '#1b1a17' }
		});
		const email = `th-${stamp}@example.com`;
		const contact = await created(api, `/api/v1/orgs/${client}/contacts`, {
			firstName: 'Thea',
			lastName: stamp,
			email
		});
		await created(api, `/api/v1/contacts/${contact}/portal-access`, { role: 'client_user' });

		await portalLinkIn(page, new URL(await linkIn(email)), email);
		// The client's own theme, from a style element under the page's nonce.
		await expect(page.locator('style[data-portal-theme]')).toHaveCount(1);
		await expect.poll(() => token(page, '--hx-accent')).toBe('#b02a37');
		expect(
			await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
		).toBe('rgb(253, 246, 227)');
		const response = await reloadHydrated(page);
		const policy = response!.headers()['content-security-policy'];
		expect(policy).toMatch(/style-src 'self' 'nonce-/);
		expect(policy).not.toMatch(/style-src [^;]*unsafe-inline/);
		// Dark mode has its own.
		await page.emulateMedia({ colorScheme: 'dark' });
		await expect.poll(() => token(page, '--hx-bg')).toBe('#1b1a17');
		await page.emulateMedia({ colorScheme: 'light' });

		// Without its own, the client wears its MSP's (and Huxley's other colours).
		await setTheme(api, client, null);
		await reloadHydrated(page);
		await expect.poll(() => token(page, '--hx-accent')).toBe('#5c940d');
		expect(await token(page, '--hx-bg')).toBe('#eef1f4');
		await api.dispose();
	});
});
