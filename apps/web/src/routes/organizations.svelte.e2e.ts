import { expect, test, type APIRequestContext } from '@playwright/test';
import { apiAs, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';

const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;

async function createOrg(api: APIRequestContext, parentId: string, name: string, kind = 'client') {
	const res = await api.post('/api/v1/orgs', { data: { parentId, kind, name } });
	expect(res.ok(), await res.text()).toBeTruthy();
	return ((await res.json()) as { id: string }).id;
}

test.describe('organization tree', () => {
	test.skip(!email || !password, 'set E2E_EMAIL and E2E_PASSWORD with a running API');

	test('expands, collapses, searches, and moves by keyboard', async ({ page }) => {
		// Other tests add orgs to the same tree as this runs: only look at ours.
		const stamp = Date.now().toString(36);
		const provider = `Tree ${stamp} Provider`;
		const client = `Tree ${stamp} Client`;
		const site = `Tree ${stamp} Site`;
		const other = `Tree ${stamp} Other`;
		const api = await apiAs();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			name: string;
			parentId?: string | null;
		}[];
		const root = orgs.find((o) => !o.parentId)!;
		const providerId = await createOrg(api, root.id, provider, 'provider');
		const clientId = await createOrg(api, providerId, client);
		await createOrg(api, clientId, site);
		await createOrg(api, providerId, other);
		await api.dispose();

		await signInPage(page);
		await gotoHydrated(page, '/settings/organizations');
		const tree = page.getByRole('tree', { name: 'Organizations' });
		const row = (name: string) => tree.getByRole('treeitem', { name, exact: true });
		await expect(row(provider)).toBeVisible();
		await expect(row(provider)).toHaveAttribute('aria-level', '2');

		// Expand All, then Collapse All (the root stays open).
		await page.getByRole('button', { name: 'Expand All' }).click();
		await expect(row(site)).toBeVisible();
		await expect(row(client)).toHaveAttribute('aria-expanded', 'true');
		await page.getByRole('button', { name: 'Collapse All' }).click();
		await expect(row(client)).toBeHidden();
		await expect(row(provider)).toHaveAttribute('aria-expanded', 'false');
		await expect(row(root.name)).toHaveAttribute('aria-expanded', 'true');

		// The chevron opens one level.
		await page.getByRole('button', { name: `Expand ${provider}` }).click();
		await expect(row(client)).toBeVisible();
		await expect(row(other)).toBeVisible();
		await expect(row(site)).toBeHidden();

		// Keyboard: the WAI-ARIA tree keys.
		await row(provider).focus();
		await page.keyboard.press('ArrowRight'); // open already: to its first child
		await expect(row(client)).toBeFocused();
		await page.keyboard.press('ArrowRight'); // closed: opens it
		await expect(row(client)).toHaveAttribute('aria-expanded', 'true');
		await expect(row(site)).toBeVisible();
		await page.keyboard.press('ArrowDown');
		await expect(row(site)).toBeFocused();
		await expect(row(site)).toHaveAttribute('tabindex', '0');
		await page.keyboard.press('ArrowLeft'); // a leaf: to its parent
		await expect(row(client)).toBeFocused();
		await page.keyboard.press('ArrowLeft'); // open: closes it
		await expect(row(site)).toBeHidden();
		await page.keyboard.press('ArrowLeft');
		await expect(row(provider)).toBeFocused();

		// What is open is remembered.
		await reloadHydrated(page);
		await expect(row(provider)).toHaveAttribute('aria-expanded', 'true');
		await expect(row(client)).toHaveAttribute('aria-expanded', 'false');

		// Search keeps the matches' ancestors, highlights the matches, and hides the rest.
		await page.getByRole('textbox', { name: 'Search organizations' }).fill(`${stamp} site`);
		await expect(row(site)).toBeVisible();
		await expect(row(client)).toBeVisible();
		await expect(row(provider)).toBeVisible();
		await expect(row(other)).toBeHidden();
		await expect(row(site).locator('mark')).toHaveText([stamp, 'Site']);
		await expect(page.getByText('1 match', { exact: true })).toBeVisible();
		await page.getByRole('textbox', { name: 'Search organizations' }).fill(`${stamp} nothing`);
		await expect(page.getByText(/No organizations match/)).toBeVisible();
		await page.getByRole('button', { name: 'Clear Search' }).click();
		await expect(row(other)).toBeVisible();
		await expect(row(site)).toBeHidden();

		// Enter opens the focused org.
		await row(client).focus();
		await page.keyboard.press('Enter');
		await expect(page).toHaveURL(new RegExp(`/settings/organizations/${clientId}$`));
		await expect(page.getByRole('heading', { name: 'Organization Settings' })).toBeVisible();

		// And so does Open in the row's ⋮ menu.
		await gotoHydrated(page, '/settings/organizations');
		await page.getByRole('button', { name: `Actions for ${provider}` }).click();
		await page.getByRole('menuitem', { name: 'Open', exact: true }).click();
		await expect(page).toHaveURL(new RegExp(`/settings/organizations/${providerId}$`));
	});

	test('adds a sub-organization from the row menu, under its parent', async ({ page }) => {
		const stamp = Date.now().toString(36);
		const parent = `Menu ${stamp} Parent`;
		const child = `Menu ${stamp} Child`;
		const api = await apiAs();
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId?: string | null;
		}[];
		await createOrg(api, orgs.find((o) => !o.parentId)!.id, parent);
		await api.dispose();

		await signInPage(page);
		await gotoHydrated(page, '/settings/organizations');
		await page.getByRole('button', { name: `Actions for ${parent}` }).click();
		await page.getByRole('menuitem', { name: 'Add Sub-Organization…' }).click();
		await page.getByLabel('Name').fill(child);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByText('Organization created.')).toBeVisible();
		// Its parent opens to show it.
		const tree = page.getByRole('tree', { name: 'Organizations' });
		await expect(tree.getByRole('treeitem', { name: child, exact: true })).toHaveAttribute(
			'aria-level',
			'3'
		);
		await expect(tree.getByRole('treeitem', { name: parent, exact: true })).toHaveAttribute(
			'aria-expanded',
			'true'
		);
	});
});
