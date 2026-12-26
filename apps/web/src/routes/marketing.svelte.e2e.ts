import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a preset with crm. The test turns on
// contracts, sales and marketing.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';
const mailpit = process.env.MAILPIT_URL;

/** The unsubscribe link in the newest email to `to`, waiting for it. */
async function unsubscribeLink(to: string): Promise<string> {
	const api = await request.newContext({ baseURL: mailpit });
	try {
		for (let i = 0; i < 150; i++) {
			const search = await api.get(`/api/v1/search?query=${encodeURIComponent(`to:"${to}"`)}`);
			const { messages } = (await search.json()) as { messages: { ID: string }[] };
			if (messages.length > 0) {
				const message = (await (await api.get(`/api/v1/message/${messages[0].ID}`)).json()) as {
					Text: string;
				};
				const match = message.Text.match(/https?:\/\/\S+(\/hooks\/marketing\/unsubscribe\/\S+)/);
				// The hook is served by the API (a proxy sends /hooks/* there).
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

test.describe('marketing campaigns', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a campaign gets members from a list, responses and a deal', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales', 'marketing']) {
			const on = await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
			expect(on.status(), await on.text()).toBe(200);
		}
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const client = await api.post('/api/v1/orgs', {
			data: {
				parentId: orgs.find((o) => o.parentId === null)!.id,
				kind: 'client',
				name: `Umbrella ${stamp}`
			}
		});
		expect(client.status(), await client.text()).toBe(201);
		const clientId = ((await client.json()) as { id: string }).id;
		const contact = await api.post(`/api/v1/orgs/${clientId}/contacts`, {
			data: {
				firstName: 'Alice',
				lastName: `Abernathy ${stamp}`,
				email: `alice-${stamp}@umbrella.example`
			}
		});
		expect(contact.status(), await contact.text()).toBe(201);
		await api.dispose();
		const person = `Alice Abernathy ${stamp}`;

		await signIn(page);

		// A static list with the contact on it.
		await openFromMenu(page, 'Lists');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Lists');
		await page.getByRole('button', { name: 'New List' }).click();
		const newList = page.getByRole('dialog', { name: 'New List' });
		await newList.getByLabel('Name').fill(`Newsletter ${stamp}`);
		await newList.getByRole('button', { name: 'Add List' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Newsletter ${stamp}`);
		await page.getByRole('button', { name: 'Add Contacts' }).click();
		const addContacts = page.getByRole('dialog', { name: 'Add Contacts' });
		await addContacts.getByLabel('Find contacts').fill(stamp);
		await addContacts.getByRole('list', { name: 'Matches' }).getByRole('button').first().click();
		await addContacts.getByRole('button', { name: 'Add Chosen' }).click();
		await expect(page.getByRole('table', { name: 'Contacts' })).toContainText(person);

		// A campaign, with the list's people as members.
		await openFromMenu(page, 'Campaigns');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Campaigns');
		await page.getByRole('button', { name: 'New Campaign' }).click();
		const newCampaign = page.getByRole('dialog', { name: 'New Campaign' });
		await newCampaign.getByLabel('Name').fill(`Spring webinar ${stamp}`);
		await newCampaign.getByLabel('Type').selectOption('webinar');
		await newCampaign.getByLabel('Actual cost').fill('500');
		await newCampaign.getByRole('button', { name: 'Add Campaign' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Spring webinar ${stamp}`);

		await page.getByRole('button', { name: 'Add Members' }).click();
		const addMembers = page.getByRole('dialog', { name: 'Add Members' });
		await addMembers
			.getByLabel('Everyone on a list')
			.selectOption({ label: `Newsletter ${stamp} (1)` });
		await addMembers.getByRole('button', { name: 'Add List' }).click();
		const members = page.getByRole('table', { name: 'Members' });
		await expect(members).toContainText(person);
		await expect(members).toContainText('Targeted');

		// They registered.
		await members.getByLabel(`Select ${person}`).check();
		await page.getByLabel('Set status').selectOption('registered');
		await page.getByRole('button', { name: 'Set Status' }).click();
		await expect(members).toContainText('Registered');

		// The contact shows the campaign, and consent can be recorded there.
		await members.getByRole('link', { name: person }).click();
		await expect(page.getByRole('list', { name: 'Campaigns' })).toContainText(
			`Spring webinar ${stamp}`
		);
		await page.getByLabel('Consent').selectOption('opted_in');
		await page.getByRole('button', { name: 'Record' }).click();
		await expect(page.getByText('Consent recorded.')).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByLabel('Consent')).toHaveValue('opted_in');
	});

	test('a campaign email is tested, sent, and unsubscribed from', async ({ page }) => {
		test.skip(!mailpit, 'set MAILPIT_URL with an API that sends to Mailpit');
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const address = `bea-${stamp}@umbrella.example`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales', 'marketing']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
			kind: string;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await api.post('/api/v1/orgs', {
			data: { parentId: root, kind: 'client', name: `Wayne ${stamp}` }
		});
		const clientId = ((await client.json()) as { id: string }).id;
		const contact = await api.post(`/api/v1/orgs/${clientId}/contacts`, {
			data: { firstName: 'Bea', lastName: `Bright ${stamp}`, email: address }
		});
		const contactId = ((await contact.json()) as { id: string }).id;
		const campaign = await api.post('/api/v1/marketing/campaigns', {
			data: { orgId: root, campaign: { name: `Newsletter ${stamp}`, kind: 'email' } }
		});
		expect(campaign.status(), await campaign.text()).toBe(201);
		const campaignId = ((await campaign.json()) as { id: string }).id;
		await api.post(`/api/v1/marketing/campaigns/${campaignId}/members`, {
			data: { contactIds: [contactId] }
		});
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/marketing/campaigns/${campaignId}`);
		await page.getByLabel('Subject').fill(`December news ${stamp}`);
		await page.getByRole('button', { name: 'New Email' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`December news ${stamp}`);
		await page
			.getByLabel('Body')
			.fill('Hello {{contact.firstName}},\n\nOur **new** service desk hours.');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await expect(
			page.frameLocator('iframe[title="Email preview"]').getByText('Hello Bea')
		).toBeVisible();

		await page.getByRole('button', { name: 'Send Test' }).click();
		await expect(page.getByText(`Test sent to ${ownerEmail}.`)).toBeVisible();

		await page.getByRole('button', { name: 'Send', exact: true }).click();
		await expect(page.getByText('Sending now.')).toBeVisible();

		// The worker sends it; the link asks before it unsubscribes.
		const link = await unsubscribeLink(address);
		// eslint-disable-next-line huxley/goto-hydrated -- the API serves this page; it never hydrates.
		await page.goto(link);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Unsubscribe');
		await page.getByRole('button', { name: 'Unsubscribe' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText("You're Unsubscribed");

		await gotoHydrated(page, `/contacts/${contactId}`);
		await expect(page.getByLabel('Consent')).toHaveValue('opted_out');
		await expect(page.getByText('Address unsubscribed')).toBeVisible();
	});
});
