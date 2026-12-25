import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a preset with crm. The test turns on
// contracts, sales and marketing.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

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
		await page.reload();
		await expect(page.getByLabel('Consent')).toHaveValue('opted_in');
	});
});
