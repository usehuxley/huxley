import { expect, request, test, type Browser, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack: unsaved edits in an engine editor survive leaving the page
// (switching tabs in the tab bar) and come back; Discard drops them.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

/** Makes a snippet and a workflow through the API: their ids. */
async function make(stamp: string): Promise<{ snippet: string; workflow: string }> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	const orgId = orgs.find((o) => o.parentId === null)!.id;
	const snippet = await api.post('/api/v1/snippets', {
		data: {
			orgId,
			snippet: { key: `keep-${stamp}`, name: `Keep ${stamp}`, format: 'text', content: 'Hello' }
		}
	});
	expect(snippet.status(), await snippet.text()).toBe(201);
	const workflow = await api.post('/api/v1/workflows', {
		data: {
			orgId,
			document: {
				apiVersion: 'usehuxley.io/v1',
				kind: 'Workflow',
				metadata: { key: `keep-${stamp}`, name: `Keep ${stamp}` },
				spec: { steps: [{ id: 'greet', type: 'transform', output: 'Hi' }] }
			}
		}
	});
	expect(workflow.status(), await workflow.text()).toBe(201);
	const ids = {
		snippet: ((await snippet.json()) as { id: string }).id,
		workflow: ((await workflow.json()) as { id: string }).id
	};
	await api.dispose();
	return ids;
}

test.describe('unsaved edits', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('survive switching tabs, and Discard drops them', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const ids = await make(stamp);
		const page = await signIn(browser);
		const bar = page.getByRole('tablist', { name: 'Open work' });
		const unsaved = page.getByText('Unsaved changes', { exact: true });

		// Both open as tabs.
		await page.goto(`/snippets/${ids.snippet}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.goto(`/workflows/${ids.workflow}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

		// A YAML edit to the workflow, then over to the snippet's tab and back.
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await yaml.click();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type(`\n# kept ${stamp}`);
		await expect(unsaved).toBeVisible();
		await bar
			.getByRole('tab', { name: `Keep ${stamp}` })
			.first()
			.click();
		await expect(page).toHaveURL(new RegExp(`/snippets/${ids.snippet}$`));

		// An edit to the snippet too, then back to the workflow: its edit is back.
		const content = page.getByRole('textbox', { name: 'Snippet content' });
		await content.click();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type(` again ${stamp}`);
		await expect(unsaved).toBeVisible();
		await page.goto(`/workflows/${ids.workflow}`);
		await expect(page.getByText('Your unsaved changes are back.')).toBeVisible();
		await expect(yaml).toContainText(`# kept ${stamp}`);
		await expect(unsaved).toBeVisible();

		// Discard: back to the saved draft, and nothing comes back next time.
		await page.getByRole('button', { name: 'Discard' }).click();
		await expect(unsaved).toHaveCount(0);
		await expect(yaml).not.toContainText(`# kept ${stamp}`);

		// The snippet's edit is still kept; saving it clears it.
		await page.goto(`/snippets/${ids.snippet}`);
		await expect(content).toContainText(`again ${stamp}`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByRole('button', { name: 'Saved' })).toBeVisible();
		await page.goto(`/workflows/${ids.workflow}`);
		await expect(unsaved).toHaveCount(0);
		await page.goto(`/snippets/${ids.snippet}`);
		await expect(content).toContainText(`again ${stamp}`);
		await expect(unsaved).toHaveCount(0);
		await expect(page.getByText('Your unsaved changes are back.')).toHaveCount(0);
	});

	test('closing a tab with unsaved edits asks first', async ({ browser }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const ids = await make(stamp);
		const page = await signIn(browser);
		const bar = page.getByRole('tablist', { name: 'Open work' });
		const tab = (href: string) =>
			bar.locator('[role=presentation]').filter({ has: page.locator(`a[href="${href}"]`) });
		const workflowTab = tab(`/workflows/${ids.workflow}`);

		await page.goto(`/workflows/${ids.workflow}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('radio', { name: 'Code' }).click();
		await page.getByRole('textbox', { name: 'Workflow YAML' }).click();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type(`\n# kept ${stamp}`);
		// Its tab is marked, and stays marked from another page.
		await expect(workflowTab.getByRole('img', { name: 'Unsaved changes' })).toBeVisible();
		await page.goto(`/snippets/${ids.snippet}`);
		await expect(workflowTab.getByRole('img', { name: 'Unsaved changes' })).toBeVisible();

		// Closing it asks: saying no keeps it open, with its edits.
		page.once('dialog', (d) => {
			expect(d.message()).toContain(`Keep ${stamp} has changes that aren't saved.`);
			void d.dismiss();
		});
		await workflowTab.getByRole('button', { name: 'Close tab' }).click();
		await expect(workflowTab).toHaveCount(1);

		// Saying yes closes it and throws the edits away.
		page.once('dialog', (d) => void d.accept());
		await workflowTab.getByRole('button', { name: 'Close tab' }).click();
		await expect(workflowTab).toHaveCount(0);
		await page.goto(`/workflows/${ids.workflow}`);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Keep ${stamp}`);
		await expect(page.getByText('Unsaved changes', { exact: true })).toHaveCount(0);
		await expect(page.getByText('Your unsaved changes are back.')).toHaveCount(0);
	});
});
