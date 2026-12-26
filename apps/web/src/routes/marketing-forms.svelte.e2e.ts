import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

// Full-stack: needs the API (sending to Mailpit) and a preset with crm. The
// test turns on marketing. Sign-up forms and their confirmation links are
// pages the API serves under /hooks (a proxy sends /hooks/* there), so the
// visitor goes to the API directly; those pages never hydrate.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const mailpit = process.env.MAILPIT_URL;

/** The confirmation link in the newest email to `to`, waiting for it. */
async function confirmLink(to: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 150; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			if (messages.length > 0) {
				const message = (await (await api.get(`/api/v1/message/${messages[0].ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(/https?:\/\/\S+(\/hooks\/marketing\/confirm\/[\w-]+)/);
				if (match) return `${apiUrl}${match[1]}`;
			}
			await new Promise((r) => setTimeout(r, 200));
		}
		throw new Error(`no email to ${to}`);
	} finally {
		await api.dispose();
	}
}

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function marketingOn() {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const on = await api.put('/api/v1/modules/marketing', { data: { enabled: true } });
	expect(on.status(), await on.text()).toBe(200);
	await api.dispose();
}

test.describe('marketing sign-up forms', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a form is made, a bot is ignored, and a sign-up is confirmed only by POST', async ({
		page,
		browser
	}) => {
		test.skip(!mailpit, 'set MAILPIT_URL with an API that sends to Mailpit');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const heading = `Get Our News ${stamp}`;
		const human = `ada-${stamp}@example.com`;
		const bot = `bot-${stamp}@example.com`;
		await marketingOn();
		await signIn(page);

		// A new form starts off.
		await gotoHydrated(page, '/marketing/forms');
		await page.getByRole('button', { name: 'New Form' }).click();
		const dialog = page.getByRole('dialog', { name: 'New Sign-Up Form' });
		await dialog.getByLabel('Name').fill(`Newsletter ${stamp}`);
		await dialog.getByLabel('Heading').fill(heading);
		await dialog.getByRole('button', { name: 'Add Form' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Newsletter ${stamp}`);
		const link = (await page
			.locator('code', { hasText: '/hooks/marketing/forms/' })
			.textContent())!.trim();
		expect(link).toMatch(/\/hooks\/marketing\/forms\/[\w-]+$/);
		const publicUrl = `${apiUrl}${new URL(link).pathname}`;

		const visitor = await (await browser.newContext()).newPage();
		// eslint-disable-next-line huxley/goto-hydrated -- the API serves this page; it never hydrates.
		const off = await visitor.goto(publicUrl);
		expect(off?.status()).toBe(404);
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('Form Not Found');

		// On, with double opt-in.
		await page.getByRole('switch', { name: /double opt-in/ }).check();
		await page.getByRole('switch', { name: 'On: the public link works' }).check();
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Saved.')).toBeVisible();

		// A bot fills in the hidden field: it's thanked, and nothing is kept.
		// eslint-disable-next-line huxley/goto-hydrated -- the API serves this page; it never hydrates.
		await visitor.goto(publicUrl);
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText(heading);
		await visitor.getByRole('textbox', { name: 'Email' }).fill(bot);
		await visitor.getByRole('checkbox').check();
		await visitor.locator('input[name="website"]').fill('https://spam.example', { force: true });
		await visitor.getByRole('button', { name: 'Sign Up' }).click();
		await expect(visitor.getByText('Thanks for signing up.')).toBeVisible();

		// A person signs up and is asked to confirm by email.
		// eslint-disable-next-line huxley/goto-hydrated -- the API serves this page; it never hydrates.
		await visitor.goto(publicUrl);
		await visitor.getByRole('textbox', { name: 'Email' }).fill(human);
		await visitor.getByLabel('First Name').fill('Ada');
		await visitor.getByRole('checkbox').check();
		await visitor.getByRole('button', { name: 'Sign Up' }).click();
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('Check Your Email');

		// Opening the link (as a mail scanner would) changes nothing.
		const confirm = await confirmLink(human);
		// eslint-disable-next-line huxley/goto-hydrated -- the API serves this page; it never hydrates.
		await visitor.goto(confirm);
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('Confirm Sign-Up');
		await expect(visitor.getByText(`a•••@example.com signs up on "${heading}"`)).toBeVisible();
		await reloadHydrated(page);
		const signups = page.getByRole('table', { name: 'Sign-ups' });
		const row = signups.getByRole('row').filter({ hasText: human });
		await expect(row).toContainText('Waiting');
		await expect(signups).not.toContainText(bot);

		// The button POSTs, and that confirms.
		await visitor.getByRole('button', { name: 'Confirm' }).click();
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText(heading);
		await expect(visitor.getByText('Thanks for signing up.')).toBeVisible();
		await reloadHydrated(page);
		await expect(row).toContainText('Confirmed');
		await visitor.context().close();
	});

	test('the sender must use a domain Huxley sends or receives for', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		await marketingOn();
		await signIn(page);
		await gotoHydrated(page, '/settings/marketing');
		const from = page.getByLabel('From Address');
		const before = await from.inputValue();

		await from.fill(`news@nowhere-${stamp}.example`);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(
			page.getByText(`nowhere-${stamp}.example isn't a domain Huxley sends or receives for`)
		).toBeVisible();

		// Nothing was saved.
		await reloadHydrated(page);
		await expect(from).toHaveValue(before);
	});
});
