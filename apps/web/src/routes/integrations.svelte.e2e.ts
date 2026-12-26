import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

function spec(title: string): string {
	return `openapi: 3.0.3
info: { title: "${title}", version: "1.0" }
servers: [{ url: "https://devices.example.com/v1" }]
components:
  securitySchemes:
    token: { type: http, scheme: bearer }
security: [{ token: [] }]
paths:
  /devices:
    get:
      operationId: listDevices
      summary: List devices
      tags: [Devices]
      responses: { "200": { description: ok } }
  /devices/{id}/reboot:
    post:
      summary: Reboot a device
      tags: [Devices]
      responses: { "202": { description: queued } }
`;
}

test.describe('integrations', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('import an OpenAPI spec and see its actions', async ({ browser }) => {
		const page = await signIn(browser);
		await openFromMenu(page, 'Integrations');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Integrations');

		const title = `Devices ${Date.now().toString(36)}`;
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Import', exact: true }).click();
		const importing = page.getByRole('dialog', { name: 'Import an API' });
		await importing.getByLabel('Or paste the spec').fill(spec(title));
		await importing.getByRole('button', { name: 'Import', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);

		const actions = page.getByRole('list', { name: 'Devices actions' });
		await expect(actions).toContainText('List devices');
		await expect(actions).toContainText('post_devices_id_reboot');
		await expect(page.getByText('Bearer token', { exact: true })).toBeVisible();
		// The undeclared {id} is noted, not fatal.
		await expect(page.getByRole('list', { name: 'Import warnings' })).toContainText(
			"path parameter {id} isn't declared"
		);

		// A connection with a bearer token: the token is never shown again.
		const connections = page.getByRole('form', { name: 'New connection' });
		await connections.getByLabel('Connection name').fill('Lab devices');
		await connections.getByLabel('Token').fill('t0ken-never-shown');
		await connections.getByRole('button', { name: 'Create Connection' }).click();
		await expect(page.getByText('Connection Lab devices created.')).toBeVisible();
		const list = page.getByRole('list', { name: 'Connections' });
		await expect(list).toContainText('Lab devices');
		await expect(list).toContainText('token set');
		await expect(list).toContainText('Ready');
		await expect(page.locator('body')).not.toContainText('t0ken-never-shown');

		// A workflow calls one of its actions, picked in the visual editor.
		const integrationPage = page.url();
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		const key = `devices-flow-${Date.now().toString(36)}`;
		await page.getByLabel('Name').fill(`Devices ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Devices ${key}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Integration action/ }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByLabel('Integration', { exact: true }).selectOption({ label: title });
		await settings.getByLabel('Action', { exact: true }).selectOption({ label: 'List devices' });
		await expect(settings).toContainText('GET /devices');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		// The list: connected, healthy, its steps, and the workflow that calls it.
		await gotoHydrated(page, '/integrations');
		const row = page.getByRole('table', { name: 'Integrations' }).getByRole('row').filter({
			hasText: title
		});
		await expect(row).toContainText('Healthy');
		await expect(row).toContainText('2 steps');
		await expect(row).toContainText('1 workflow');
		await expect(row).toContainText('Bearer token');
		// The status filter keeps it under Healthy and hides it under Failing.
		const status = page.getByRole('button', { name: 'Status', exact: true });
		await status.click();
		await page.getByRole('checkbox', { name: /^Failing/ }).check();
		await expect(row).toHaveCount(0);
		await page.getByRole('checkbox', { name: /^Failing/ }).uncheck();
		await page.getByRole('checkbox', { name: /^Healthy/ }).check();
		await page.keyboard.press('Escape');
		await expect(row).toBeVisible();
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await row.click();
		const drawer = page.getByRole('dialog', { name: title });
		await expect(drawer).toContainText('Lab devices');
		await expect(drawer).toContainText(`Devices ${key}`);
		await drawer.getByRole('link', { name: 'Manage' }).click();
		await expect(page).toHaveURL(integrationPage);

		// A newer spec is reviewed first; dropping an action is flagged.
		const newer = spec(title)
			.replace('"1.0"', '"1.1"')
			.replace(/ {2}\/devices\/\{id\}\/reboot:[\s\S]*$/, '');
		await page.getByLabel('Or paste the newer spec').fill(newer);
		await page.getByRole('button', { name: 'Review Changes' }).click();
		const review = page.getByRole('region', { name: 'Update review' });
		await expect(review).toContainText('can break workflows or connections');
		await expect(review).toContainText('post_devices_id_reboot');
		await expect(page.getByRole('list', { name: 'Versions' })).not.toContainText('Version 2');
		await review.getByRole('button', { name: 'Apply as a New Version' }).click();
		await expect(page.getByText('Imported as version 2.')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Versions' })).toContainText('Version 2');

		// Roll back: version 1 is current again, with its reboot action.
		await page.getByRole('button', { name: 'Make Current' }).click();
		await expect(page.getByText('Version 1 is current.')).toBeVisible();
		await expect(actions).toContainText('post_devices_id_reboot');
	});

	test('a connection is edited and its secret replaced in place', async ({ browser }) => {
		const page = await signIn(browser);
		await gotoHydrated(page, '/integrations');
		const title = `Edit devices ${Date.now().toString(36)}`;
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await page.getByRole('button', { name: 'Import', exact: true }).click();
		const importing = page.getByRole('dialog', { name: 'Import an API' });
		await importing.getByLabel('Or paste the spec').fill(spec(title));
		await importing.getByRole('button', { name: 'Import', exact: true }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(title);

		const connections = page.getByRole('form', { name: 'New connection' });
		await connections.getByLabel('Connection name').fill('Edit lab');
		await connections.getByLabel('Token').fill('first-t0ken-hidden');
		await connections.getByRole('button', { name: 'Create Connection' }).click();
		await expect(page.getByText('Connection Edit lab created.')).toBeVisible();
		await page.getByRole('link', { name: 'Edit Edit lab' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Edit lab');

		// The secret is set, never shown: an empty field keeps it.
		const edit = page.getByRole('form', { name: 'Edit connection' });
		await expect(edit).toContainText('Set. Leave empty to keep it.');
		await expect(edit.getByLabel('Token')).toHaveValue('');
		await edit.getByLabel('Connection name').fill('Edit lab renamed');
		await edit.getByRole('button', { name: 'Save Changes' }).click();
		await expect(page.getByText('Saved Edit lab renamed.')).toBeVisible();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Edit lab renamed');
		await expect(edit).toContainText('Set. Leave empty to keep it.');

		// Replacing it: the new value isn't on the page afterwards either.
		await edit.getByLabel('Token').fill('second-t0ken-hidden');
		await edit.getByRole('button', { name: 'Save Changes' }).click();
		await expect(page.getByText('Saved Edit lab renamed.')).toBeVisible();
		await expect(edit.getByLabel('Token')).toHaveValue('');
		await reloadHydrated(page);
		await expect(page.locator('body')).not.toContainText('first-t0ken-hidden');
		await expect(page.locator('body')).not.toContainText('second-t0ken-hidden');
		await expect(page.getByRole('form', { name: 'Edit connection' })).toContainText('Secrets set:');
	});

	test('an integration pack is installed from a registry', async ({ browser }) => {
		// CI serves packs/msgraph in its e2e registry (and sets E2E_PACK_REGISTRY).
		test.skip(!process.env.E2E_PACK_REGISTRY, 'set E2E_PACK_REGISTRY with a registry serving it');
		const page = await signIn(browser);
		await gotoHydrated(page, '/integrations');
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await expect(page.getByRole('dialog', { name: 'Add Integration' })).toBeVisible();
		await page.getByRole('button', { name: 'Review Microsoft Graph' }).click();
		// The review is the Packs page's.
		await expect(page).toHaveURL(/\/settings\/packs/);
		await expect(page.getByTestId('pack-review')).toContainText('huxley/msgraph');
		await page.getByRole('button', { name: 'Install' }).click();
		await expect(page.getByText('Installed huxley/msgraph')).toBeVisible();
		await gotoHydrated(page, '/integrations');
		await page
			.getByRole('table', { name: 'Integrations' })
			.getByRole('button', { name: 'Microsoft Graph' })
			.first()
			.click();
		await page
			.getByRole('dialog', { name: 'Microsoft Graph' })
			.getByRole('link', { name: 'Manage' })
			.click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Microsoft Graph');
		await expect(page.getByText('listUsers').first()).toBeVisible();

		// Your own name for an action, and one hidden from the picker.
		const users = page.getByRole('listitem').filter({ hasText: 'listUsers ·' });
		await users.getByText('Edit').click();
		await users.getByLabel('Name').fill('Find people');
		await users.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Saved your changes to listUsers.')).toBeVisible();
		await expect(page.getByText('Find people')).toBeVisible();
		const remove = page.getByRole('listitem').filter({ hasText: 'deleteUser ·' });
		await remove.getByText('Edit').click();
		await remove.getByLabel(/Hide it from the action picker/).check();
		await remove.getByRole('button', { name: 'Save' }).click();
		await expect(remove.getByText('Hidden', { exact: true })).toBeVisible();

		// A rate limit for its calls.
		await page.getByLabel('Calls').fill('60');
		await page.getByLabel('Per seconds').fill('60');
		await page.getByRole('button', { name: 'Save' }).last().click();
		await expect(page.getByText('At most 60 calls per 60s per connection.')).toBeVisible();
		// Installed: listed, and no longer offered in the catalog.
		await gotoHydrated(page, '/integrations');
		await expect(page.getByRole('table', { name: 'Integrations' })).toContainText(
			'Microsoft Graph'
		);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('button', { name: 'Add Integration' }).click();
		await expect(page.getByRole('dialog', { name: 'Add Integration' })).toBeVisible();
		await expect(page.getByRole('button', { name: 'Review Microsoft Graph' })).toHaveCount(0);
	});
});
