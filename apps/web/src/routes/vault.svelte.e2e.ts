import { readFileSync } from 'node:fs';
import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { encryptForRequest } from '@usehuxley/ui/secret-links';

// Full-stack: needs the API and the service-desk preset (Clients). The
// vault module is optional: the test turns it on.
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

/** Turns the vault on and makes a client: its id. */
async function setUp(stamp: string) {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const on = await api.put('/api/v1/modules/vault', { data: { enabled: true } });
	expect(on.status(), await on.text()).toBe(200);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const client = await api.post('/api/v1/orgs', {
		data: {
			parentId: orgs.find((o) => o.parentId === null)!.id,
			kind: 'client',
			name: `Vault ${stamp}`
		}
	});
	expect(client.status(), await client.text()).toBe(201);
	const { id } = (await client.json()) as { id: string };
	await api.dispose();
	return id;
}

test.describe('credential vault', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'clients are off in this run');

	test('a password is added, revealed with a reason, changed and deleted', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=vault`);
		const panel = page.getByRole('tabpanel');
		await expect(panel.getByText('No passwords yet')).toBeVisible();

		await expect(async () => {
			await panel.getByRole('button', { name: 'Add', exact: true }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name', { exact: true }).fill('Firewall admin');
		await dialog.getByLabel('Username').fill('admin');
		await dialog.getByLabel('Address').fill('https://10.0.0.1');
		await dialog.getByLabel('Secret', { exact: true }).fill(`Hunter2-${stamp}`);
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Added.')).toBeVisible();

		// Never on the page until revealed; revealed with a reason, then hidden.
		const list = page.getByRole('list', { name: 'Passwords' });
		await expect(list).toContainText('Firewall admin');
		await expect(page.locator('body')).not.toContainText(`Hunter2-${stamp}`);
		await expect(list).toContainText('Never revealed');
		await list.getByRole('button', { name: 'Reveal the secret of Firewall admin' }).click();
		await page.getByLabel('Reason').fill('Ticket T-9');
		await page.getByRole('dialog').getByRole('button', { name: 'Reveal' }).click();
		await expect(page.getByTestId('vault-secret')).toContainText(`Hunter2-${stamp}`);
		await list.getByRole('button', { name: 'Hide the secret of Firewall admin' }).click();
		await expect(page.locator('body')).not.toContainText(`Hunter2-${stamp}`);
		await reloadHydrated(page);
		await expect(page.getByRole('list', { name: 'Passwords' })).toContainText('Last revealed');

		// A new secret replaces the old.
		await page.getByRole('button', { name: 'Edit Firewall admin' }).click();
		await page.getByRole('dialog').getByLabel('Secret', { exact: true }).fill(`Rotated-${stamp}`);
		await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await page.getByRole('button', { name: 'Reveal the secret of Firewall admin' }).click();
		await page.getByRole('dialog').getByRole('button', { name: 'Reveal' }).click();
		await expect(page.getByTestId('vault-secret')).toContainText(`Rotated-${stamp}`);

		// Deleted.
		await page.getByRole('button', { name: 'Edit Firewall admin' }).click();
		await page.getByRole('dialog').getByRole('button', { name: 'Delete' }).click();
		await expect(page.getByRole('tabpanel').getByText('No passwords yet')).toBeVisible();
	});

	test('an SNMP credential shows its settings, never its keys', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=vault`);
		const panel = page.getByRole('tabpanel');
		await expect(async () => {
			await panel.getByRole('button', { name: 'Add', exact: true }).click();
			await expect(page.getByRole('dialog')).toBeVisible({ timeout: 1000 });
		}).toPass({ timeout: 15_000 });
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('Name', { exact: true }).fill('Switches');
		await dialog.getByLabel('Kind').selectOption('snmp');
		await expect(dialog.getByLabel('Secret', { exact: true })).toHaveCount(0);
		await dialog.getByLabel('SNMPv3 User').fill('huxley');
		await dialog.getByLabel('Authentication', { exact: true }).selectOption('sha512');
		await dialog.getByLabel('Authentication Key').fill(`auth-${stamp}`);
		await dialog.getByLabel('Privacy', { exact: true }).selectOption('aes256');
		// A key that's too short is refused where it was typed.
		await dialog.getByLabel('Privacy Key').fill('short');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(dialog.getByText(/8 to 128 characters/)).toBeVisible();
		await dialog.getByLabel('Privacy Key').fill(`priv-${stamp}`);
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Added.')).toBeVisible();

		const list = page.getByRole('list', { name: 'Passwords' });
		await expect(list).toContainText('SNMP v3 · Authentication and privacy · SHA-512 · AES-256');
		await expect(page.locator('body')).not.toContainText(`auth-${stamp}`);
		await list.getByRole('button', { name: 'Reveal the secret of Switches' }).click();
		await page.getByLabel('Reason').fill('Checking the switch');
		await page.getByRole('dialog').getByRole('button', { name: 'Reveal' }).click();
		await expect(page.getByTestId('vault-secret')).toContainText(
			`Authentication key: auth-${stamp}`
		);
		await expect(page.getByTestId('vault-secret')).toContainText(`Privacy key: priv-${stamp}`);

		// The protocol changes, the keys stay.
		await page.getByRole('button', { name: 'Edit Switches' }).click();
		await page.getByRole('dialog').getByLabel('Privacy', { exact: true }).selectOption('aes128');
		await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await expect(list).toContainText('SHA-512 · AES-128');
	});

	test('a file a client sends is saved to the vault and downloaded', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const on = await api.put('/api/v1/modules/secret_links', { data: { enabled: true } });
		expect(on.status(), await on.text()).toBe(200);
		const made = await api.post('/api/v1/secret-requests', {
			data: { orgId: client, label: `Cert ${stamp}`, allowFile: true }
		});
		expect(made.status(), await made.text()).toBe(201);
		const { url, request: asked } = (await made.json()) as {
			url: string;
			request: { id: string };
		};
		// The client answers with a file, encrypted as their browser does.
		const token = new URL(url).pathname.split('/').pop()!;
		const shown = (await (await api.get(`/api/portal/v1/secret-requests/${token}`)).json()) as {
			publicKey: string;
		};
		const sealed = await encryptForRequest(shown.publicKey, {
			file: {
				name: 'vpn.pem',
				type: 'application/x-pem-file',
				data: new TextEncoder().encode(`key-${stamp}`)
			}
		});
		const sent = await api.post(`/api/portal/v1/secret-requests/${token}`, {
			data: { ...sealed, hasFile: true }
		});
		expect(sent.status(), await sent.text()).toBe(204);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/secret-links/requests/${asked.id}`);
		// Saving takes your own reveal first (sc-378).
		const store = page.getByRole('button', { name: 'Save to Vault' });
		await expect(store).toBeDisabled();
		await expect(page.getByText('Reveal the answer first.')).toBeVisible();
		await page.getByRole('button', { name: 'Reveal' }).click();
		await expect(page.getByRole('link', { name: 'Download vpn.pem' })).toBeVisible();
		await expect(store).toBeEnabled();
		// The reveal is on record for you, so it stays enabled after a reload.
		await reloadHydrated(page);
		await expect(store).toBeEnabled();
		await expect(page.getByText('Reveal the answer first.')).toBeHidden();
		await page.getByLabel('Vault item name').fill(`VPN cert ${stamp}`);
		await store.click();
		await expect(page.getByText('Saved to the vault, and deleted from here.')).toBeVisible();

		await gotoHydrated(page, `/clients/${client}?tab=vault`);
		const list = page.getByRole('list', { name: 'Passwords' });
		await expect(list).toContainText(`VPN cert ${stamp}`);
		await expect(list).toContainText('vpn.pem');
		await expect(page.locator('body')).not.toContainText(`key-${stamp}`);
		await list.getByRole('button', { name: `Download the file of VPN cert ${stamp}` }).click();
		await page.getByLabel('Reason').fill('Installing it');
		const download = page.waitForEvent('download');
		await page.getByRole('dialog').getByRole('button', { name: 'Download' }).click();
		expect((await download).suggestedFilename()).toBe('vpn.pem');
		await reloadHydrated(page);
		await expect(page.getByRole('list', { name: 'Passwords' })).toContainText('Last revealed');
	});

	test('a file is uploaded from Edit, downloaded and replaced', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const made = await api.post('/api/v1/vault/items', {
			data: { orgId: client, name: `Router ${stamp}`, kind: 'other' }
		});
		expect(made.status(), await made.text()).toBe(201);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=vault`);
		const list = page.getByRole('list', { name: 'Passwords' });
		await expect(list).toContainText(`Router ${stamp}`);
		await page.getByRole('button', { name: `Edit Router ${stamp}` }).click();
		const dialog = page.getByRole('dialog');
		await dialog.getByLabel('File', { exact: true }).setInputFiles({
			name: 'router.conf',
			mimeType: 'text/plain',
			buffer: Buffer.from(`config-${stamp}`)
		});
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Saved.')).toBeVisible();
		await expect(list).toContainText('router.conf');
		await expect(page.locator('body')).not.toContainText(`config-${stamp}`);

		// Downloaded as it was sent.
		await list.getByRole('button', { name: `Download the file of Router ${stamp}` }).click();
		await page.getByLabel('Reason').fill('Restoring the router');
		const download = page.waitForEvent('download');
		await page.getByRole('dialog').getByRole('button', { name: 'Download' }).click();
		const file = await download;
		expect(file.suggestedFilename()).toBe('router.conf');
		const path = await file.path();
		expect(readFileSync(path, 'utf8')).toBe(`config-${stamp}`);

		// Another file replaces it.
		await page.getByRole('button', { name: `Edit Router ${stamp}` }).click();
		await expect(page.getByRole('dialog').getByText('Replaces router.conf')).toBeVisible();
		await page
			.getByRole('dialog')
			.getByLabel('File', { exact: true })
			.setInputFiles({ name: 'router-v2.conf', mimeType: 'text/plain', buffer: Buffer.from('v2') });
		await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click();
		await expect(list).toContainText('router-v2.conf');
		await reloadHydrated(page);
		await expect(page.getByRole('list', { name: 'Passwords' })).toContainText('router-v2.conf');
	});

	test("a client's documentation lists its articles", async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const client = await setUp(stamp);
		await signIn(page);
		await gotoHydrated(page, `/clients/${client}?tab=documentation`);
		await expect(page.getByRole('tabpanel').getByText('No documentation yet.')).toBeVisible();
		await page.getByRole('link', { name: 'New Document' }).click();
		await page.getByLabel('Title').fill(`Network ${stamp}`);
		// Written for this client.
		await expect(page.getByLabel('Organization', { exact: true })).toHaveValue(client);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Network ${stamp}`);
		await gotoHydrated(page, `/clients/${client}?tab=documentation`);
		await expect(page.getByRole('list', { name: 'Documentation' })).toContainText(
			`Network ${stamp}`
		);
	});
});
