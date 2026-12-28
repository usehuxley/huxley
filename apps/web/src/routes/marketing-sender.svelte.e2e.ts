import { expect, request, test, type APIRequestContext, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openMore } from '#lib/testing/workflows.ts';

// Full-stack: needs the API (sending to Mailpit's SMTP on 127.0.0.1:1025)
// and a preset with crm. The tests turn marketing on (sc-337).
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const mailpit = process.env.MAILPIT_URL;

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

/** The owner's API session, with marketing on. */
async function ownerApi(): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const on = await api.put('/api/v1/modules/marketing', { data: { enabled: true } });
	expect(on.status(), await on.text()).toBe(200);
	return api;
}

/** Saves the marketing settings with `mailbox` as the bounce mailbox. */
async function bounceMailbox(api: APIRequestContext, mailbox: string | null) {
	const s = (await (await api.get('/api/v1/marketing/settings')).json()) as Record<string, unknown>;
	const saved = await api.put('/api/v1/marketing/settings', {
		data: {
			consentMode: s.consentMode,
			sendRate: s.sendRate,
			trackOpens: s.trackOpens,
			trackClicks: s.trackClicks,
			footer: s.footer,
			fromName: s.fromName,
			fromAddress: s.fromAddress,
			replyTo: s.replyTo,
			senderDomains: s.senderDomains,
			bounceMailboxId: mailbox,
			version: s.version
		}
	});
	expect(saved.status(), await saved.text()).toBe(200);
}

/** Whether an email to `to` arrives in Mailpit. */
async function emailed(to: string): Promise<boolean> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 150; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			if (((await search.json()) as { messages: unknown[] }).messages.length > 0) return true;
			await new Promise((r) => setTimeout(r, 200));
		}
		return false;
	} finally {
		await api.dispose();
	}
}

test.describe('marketing sender and form-link sign-ups', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('the DNS check and a mailer just for marketing', async ({ page }) => {
		test.skip(!mailpit, 'set MAILPIT_URL with an API that sends to Mailpit');
		await (await ownerApi()).dispose();
		await signIn(page);
		await gotoHydrated(page, '/settings/marketing');

		// A selector that isn't a DNS name is refused before any lookup.
		const selector = page.getByLabel('DKIM Selector');
		await selector.fill('not a selector!');
		await page.getByRole('button', { name: 'Check DNS' }).click();
		await expect(page.getByRole('alert')).toContainText('letters, digits, hyphens');

		// Without one, it looks the sender's SPF and DMARC up (whatever public
		// DNS says, or that the From address isn't saved yet).
		await selector.fill('');
		await page.getByRole('button', { name: 'Check DNS' }).click();
		const records = page.getByRole('list', { name: 'DNS records' });
		await expect(records.or(page.getByRole('alert'))).toBeVisible();
		if (await records.isVisible()) {
			await expect(records).toContainText('SPF');
			await expect(records).toContainText('DMARC');
			await expect(records).toContainText('Not checked: no selector.');
		}

		// The marketing mailer: off until saved, then used, then removed.
		const status = page.getByTestId('marketing-mailer-status');
		await expect(status).toHaveText('Not set up: marketing email goes through the system email.');
		await page.locator('#email-from').fill('Marketing <news@example.com>');
		await page.locator('#email-host').fill('127.0.0.1');
		await page.locator('#email-port').fill('1025');
		await page.locator('#email-security').selectOption('none');
		await page.getByRole('button', { name: 'Save Mailer' }).click();
		await expect(page.getByText('Saved. Huxley sends with these settings now.')).toBeVisible();
		await reloadHydrated(page);
		await expect(status).toContainText('Marketing email goes through this account.');

		await page.getByRole('button', { name: 'Remove' }).click();
		await expect(status).toHaveText('Not set up: marketing email goes through the system email.');
		await reloadHydrated(page);
		await expect(status).toHaveText('Not set up: marketing email goes through the system email.');
	});

	test('the plus-addressing check watches the bounce mailbox', async ({ page }) => {
		test.skip(!mailpit, 'set MAILPIT_URL with an API that sends to Mailpit');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await ownerApi();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		// Mailboxes are the service desk's.
		const desk = await api.put('/api/v1/modules/servicedesk', { data: { enabled: true } });
		expect(desk.status(), await desk.text()).toBe(200);
		const address = `bounces.${stamp}@example.com`;
		const made = await api.post('/api/v1/mailboxes', {
			data: { orgId, name: `Bounces ${stamp}`, address, purpose: 'marketing_bounces' }
		});
		expect(made.status(), await made.text()).toBe(201);
		const mailbox = ((await made.json()) as { id: string }).id;
		await bounceMailbox(api, mailbox);

		await signIn(page);
		await gotoHydrated(page, '/settings/marketing');
		await page.getByRole('button', { name: 'Check Plus Addressing' }).click();
		const result = page.getByTestId('plus-check');
		await expect(result).toContainText('Waiting');
		const plus = (await result.locator('code').textContent())!.trim();
		expect(plus).toMatch(new RegExp(`^bounces\\.${stamp}\\+[0-9a-f]{40}@example\\.com$`));

		// The probe went out over SMTP (to Mailpit); deliver it to the bounce
		// mailbox as forwarding would, and the check passes.
		expect(await emailed(plus)).toBe(true);
		const mp = await request.newContext({ baseURL: mailpit });
		const found = (await (
			await mp.get(`/api/v1/search?query=${encodeURIComponent(`to:"${plus}"`)}`)
		).json()) as { messages: { ID: string }[] };
		const raw = await (await mp.get(`/api/v1/message/${found.messages[0].ID}/raw`)).body();
		await mp.dispose();
		const delivered = await api.post(`/api/v1/mailboxes/${mailbox}/messages`, {
			headers: { 'content-type': 'message/rfc822' },
			data: raw
		});
		expect(delivered.status(), await delivered.text()).toBe(202);
		// The page checks again by itself while it waits.
		await expect(result).toContainText('Works', { timeout: 20_000 });
		await expect(result).toContainText('takes plus addresses');

		// Leave the instance without a bounce mailbox, as other tests expect.
		await bounceMailbox(api, null);
		await api.dispose();
	});

	test('a form link that also signs people up', async ({ page, browser }) => {
		test.skip(!mailpit, 'set MAILPIT_URL with an API that sends to Mailpit');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await ownerApi();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const signup = await api.post('/api/v1/marketing/forms', {
			data: {
				orgId,
				form: {
					name: `Events ${stamp}`,
					title: 'Our Events',
					consentText: `Email me about events ${stamp}.`,
					thanks: 'Thanks.'
				}
			}
		});
		expect(signup.status(), await signup.text()).toBe(201);
		const made = await api.post('/api/v1/forms', {
			data: {
				orgId,
				publish: true,
				form: {
					key: `register-${stamp}`,
					name: `Register ${stamp}`,
					schema: {
						type: 'object',
						required: ['email'],
						properties: {
							email: { type: 'string', title: 'Email' },
							first: { type: 'string', title: 'First name' }
						}
					}
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		const { id } = (await made.json()) as { id: string };
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/forms/${id}/edit`);
		await openMore(page, 'Public Links…');
		await page.getByLabel('Link name').fill('Event page');
		await page
			.getByLabel('Marketing Sign-Up (optional)')
			.selectOption({ label: `Events ${stamp}` });
		await expect(page.getByLabel('Email Field')).toHaveValue('email');
		await page.getByLabel('First Name Field').selectOption('first');
		await page.getByRole('button', { name: 'Make a Link' }).click();
		const url = (await page.getByTestId('form-link').textContent())!.trim();

		// A visitor ticks the box: their answers go in and they're emailed a
		// confirmation link.
		const visitor = await (await browser.newContext()).newPage();
		const email = `ada-${stamp}@example.com`;
		await gotoHydrated(visitor, url);
		await expect(visitor.getByText(`Email me about events ${stamp}.`)).toBeVisible();
		await visitor.getByRole('textbox', { name: /^Email/ }).fill(email);
		await visitor.getByLabel('First name').fill('Ada');
		await visitor.getByRole('checkbox').check();
		await visitor.getByRole('button', { name: 'Send' }).click();
		await expect(visitor.getByText('We also emailed you a link')).toBeVisible();
		expect(await emailed(email)).toBe(true);
		await visitor.context().close();
	});
});
