import { expect, request, test, type Browser, type Page } from '@playwright/test';
import {
	signInApi,
	signInPage,
	goBackHydrated,
	gotoHydrated,
	reloadHydrated
} from '@usehuxley/e2e';
import { openNewWorkflow } from '#lib/testing/lists.ts';
import { openMore, publishVersion, startRun } from '#lib/testing/workflows.ts';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack: needs the API (with its workers) and a bootstrapped owner.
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

function definition(key: string, output: string): string {
	return `apiVersion: usehuxley.io/v1
kind: Workflow
metadata:
  key: ${key}
  name: Greeter ${key}
spec:
  inputs:
    type: object
    required: [name]
    properties:
      name: { type: string }
  steps:
    # Still running when the run page loads: it must follow the run live.
    - id: pause
      type: wait
      duration: 1s
    - id: greet
      type: transform
      output: "${output}"
    - id: names
      type: foreach
      items: "{{ ['a', 'b'] }}"
      steps:
        - id: shout
          type: transform
          output: "{{ item | upper }}"
  outputs:
    greeting: "{{ steps.greet.output }}"
    letters: "{{ steps.names.output }}"
`;
}

test.describe('workflows', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);

	test('triggers are added, switched off and removed on the canvas', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `triggers-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Triggers ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Triggers ${key}`);

		// Start opens what starts the workflow.
		const start = page.getByRole('button', { name: /^Start: .*Edit triggers$/ });
		await start.click();
		const panel = page.getByRole('group', { name: 'Triggers' });
		const card = (name: string) =>
			panel.locator('details').filter({ has: page.locator('summary', { hasText: name }) });
		// Toasts pile up: a save is done when nothing is unsaved.
		const save = async () => {
			await page.getByRole('button', { name: 'Save Draft' }).click();
			await expect(page.getByText('Unsaved changes')).toHaveCount(0);
		};
		const open = (name: string) =>
			card(name).evaluate((d) => {
				(d as HTMLDetailsElement).open = true;
			});

		// A schedule with a bad cron is reported against it.
		await panel.getByLabel('Add a trigger').selectOption('schedule');
		await panel.getByRole('button', { name: 'Add', exact: true }).click();
		const cron = card('Schedule').getByLabel('Cron');
		await cron.fill('every morning');
		await cron.blur();
		await panel.getByLabel('Add a trigger').selectOption('webhook');
		await panel.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(start).toContainText('Schedule, Webhook');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved, with 1 problem')).toBeVisible();
		await expect(card('Schedule')).toContainText('use five fields');
		await expect(start).toHaveAccessibleName(/Schedule/);

		await card('Schedule').getByLabel('Cron').fill('0 7 * * *');
		await card('Schedule').getByLabel('Cron').blur();
		await save();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();
		// The published triggers show in the overview, with nothing selected.
		const closePanel = () =>
			page
				.getByRole('complementary', { name: 'Side panel' })
				.getByRole('button', { name: 'Close' })
				.click();
		await closePanel();
		const listed = page.getByRole('list', { name: 'Published triggers' });
		await expect(listed).toContainText('schedule');
		await expect(listed).toContainText('/hooks/wh_');
		await expect(listed.getByText('Off', { exact: true })).toHaveCount(0);

		// Switched off: kept, but marked, and its address stays.
		if (!(await panel.isVisible())) await start.click();
		await open('Webhook');
		await card('Webhook').getByLabel('Starts runs').uncheck();
		await expect(start).toContainText('Webhook (off)');
		await save();
		await publishVersion(page, 2);
		await expect(page.getByText('Version 2 published')).toBeVisible();
		await closePanel();
		await expect(listed.getByText('Off', { exact: true })).toHaveCount(1);
		await expect(listed).toContainText('/hooks/wh_');

		// Removed: the YAML no longer has it.
		if (!(await panel.isVisible())) await start.click();
		await open('Schedule');
		await card('Schedule').getByRole('button', { name: 'Remove Trigger' }).click();
		await expect(start).toContainText('Webhook (off)');
		await expect(start).not.toContainText('Schedule');
		await save();
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('disabled: true');
		await expect(yaml).not.toContainText('type: schedule');
	});

	test('a feed trigger polls a feed address', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `feed-trigger-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Feed Trigger ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Feed Trigger ${key}`);

		const start = page.getByRole('button', { name: /^Start: .*Edit triggers$/ });
		await start.click();
		const panel = page.getByRole('group', { name: 'Triggers' });
		const card = panel
			.locator('details')
			.filter({ has: page.locator('summary', { hasText: 'Feed' }) });
		await panel.getByLabel('Add a trigger').selectOption({ label: 'Feed' });
		await panel.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(start).toContainText('Feed');
		// Not a web address: reported against the trigger.
		const address = card.getByLabel('Feed address');
		await address.fill('ftp://status.example/feed.xml');
		await address.blur();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved, with 1 problem')).toBeVisible();
		await expect(card).toContainText('an http(s) address');
		// Cleared, it stays a feed trigger.
		await address.fill('');
		await address.blur();
		await expect(card.getByLabel('Feed address')).toBeVisible();
		await address.fill('https://status.example/feed.xml');
		await address.blur();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Unsaved changes')).toHaveCount(0);
		await expect(card).not.toContainText('an http(s) address');
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: poll');
		await expect(yaml).toContainText('feed: https://status.example/feed.xml');
		await expect(yaml).toContainText('interval: 15m');
	});

	test('a long workflow scrolls inside the YAML editor, not the page', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `long-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Long ${key}`);
		// The key follows the name until it's changed; cleared, it follows again.
		const keyField = page.getByLabel('Key', { exact: true });
		await expect(keyField).toHaveValue(`long-${key}`);
		await keyField.fill(key);
		await page.getByLabel('Name').fill(`Long ${key}!`);
		await expect(keyField).toHaveValue(key);
		await keyField.fill('');
		await page.getByLabel('Name').fill(`Long ${key}`);
		await expect(keyField).toHaveValue(`long-${key}`);
		await keyField.fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Long ${key}`);
		await page.getByRole('radio', { name: 'Code' }).click();
		const steps = Array.from(
			{ length: 80 },
			(_, i) => `    - id: step_${i}\n      type: transform\n      output: "{{ inputs.name }}"`
		).join('\n');
		const editor = page.getByRole('textbox', { name: 'Workflow YAML' });
		await editor.fill(
			`apiVersion: usehuxley.io/v1\nkind: Workflow\nmetadata: { key: ${key}, name: Long ${key} }\nspec:\n  steps:\n${steps}\n`
		);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Unsaved changes')).toHaveCount(0);
		// The editor ends on screen; the page itself doesn't grow or scroll.
		await expect
			.poll(() => page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight))
			.toBeLessThanOrEqual(0);
		const box = await page.locator('.code-editor').first().boundingBox();
		expect(box!.y + box!.height).toBeLessThanOrEqual(page.viewportSize()!.height);
	});

	test('build, publish and run a workflow', async ({ browser }) => {
		const page = await signIn(browser);
		await openFromMenu(page, 'Workflows');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Workflows');

		const key = `greeter-${Date.now().toString(36)}`;
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Greeter ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Greeter ${key}`);
		await expect(page.getByText('Not published', { exact: true })).toBeVisible();

		// A broken reference saves, and is reported.
		await page.getByRole('radio', { name: 'Code' }).click();
		const editor = page.getByRole('textbox', { name: 'Workflow YAML' });
		await editor.fill(definition(key, 'Hi {{ steps.nope.output }}'));
		await page.getByRole('button', { name: 'Save Draft' }).click();
		const problems = page.getByRole('list', { name: 'Problems' });
		await expect(problems).toContainText('there is no step "nope"');
		await page.getByRole('button', { name: 'Publish v1', exact: true }).click();
		const publishing = page.getByRole('dialog', { name: 'Publish Version 1' });
		await expect(publishing.getByRole('button', { name: 'Publish Version 1' })).toBeDisabled();
		await page.keyboard.press('Escape');

		// Fixed, saved and published.
		await editor.fill(definition(key, 'Hi {{ inputs.name }}'));
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await expect(problems).toHaveCount(0);
		await publishVersion(page, 1, 'First version');
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Run it; the run page follows it to the end.
		await startRun(page, { inputs: '{"name": "Ada"}', version: 1 });
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Run');
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		const outputs = page.getByLabel('Run outputs');
		await expect(outputs).toContainText('"greeting": "Hi Ada"');
		await expect(outputs).toContainText('"B"');
		await expect(page.getByRole('list', { name: 'Steps' })).toContainText('shout[1]');

		// Back on the workflow, the run is listed.
		await page.getByRole('link', { name: `Greeter ${key}` }).click();
		await expect(
			page.getByRole('list', { name: 'Recent Runs' }).getByText('Succeeded')
		).toBeVisible();

		// The published version and the draft are the same.
		await page.getByRole('button', { name: 'Versions', exact: true }).click();
		await page.getByRole('link', { name: 'Compare Versions' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Compare Versions');
		await expect(page.getByText('No differences.')).toBeVisible();
	});

	test('a workflow is renamed and described from the editor', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `details-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Details ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Details ${key}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });

		// From the title: a new name and a description, saved to the draft.
		await page.getByRole('button', { name: 'Rename or describe the workflow' }).click();
		const dialog = page.getByRole('dialog', { name: 'Name and Description' });
		await dialog.getByLabel('Name').fill(`Retitled ${key}`);
		await dialog.getByLabel('Description').fill('Says hello.');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Details saved to the draft.')).toBeVisible();
		await expect(dialog).toBeHidden();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Retitled ${key}`);
		await expect(page.getByText('Says hello.')).toBeVisible();

		// From the title again, with an unsaved YAML edit: the edit is saved with it.
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText(`name: Retitled ${key}`);
		await yaml.fill(`apiVersion: usehuxley.io/v1
kind: Workflow
metadata:
  key: ${key}
  name: Retitled ${key}
  description: Says hello.
spec:
  steps:
    - { id: kept, type: transform, output: x }
`);
		await page.getByRole('button', { name: 'Rename or describe the workflow' }).click();
		await dialog.getByLabel('Description').fill('');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(dialog).toBeHidden();
		await expect(yaml).toContainText('id: kept');
		await expect(yaml).not.toContainText('description');
	});

	test('workflows are organized in folders', async ({ browser }) => {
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
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		for (const which of ['north', 'south']) {
			const key = `fold-${which}-${stamp}`;
			const made = await api.post('/api/v1/workflows', {
				data: {
					orgId,
					document: {
						apiVersion: 'usehuxley.io/v1',
						kind: 'Workflow',
						metadata: { key, name: `Folder test ${which} ${stamp}` },
						spec: { steps: [{ id: 'a', type: 'transform', output: 'x' }] }
					}
				}
			});
			expect(made.status(), await made.text()).toBe(201);
		}
		await api.dispose();

		const page = await signIn(browser);
		await gotoHydrated(page, '/workflows');
		const table = page.getByRole('table', { name: 'Workflows' });
		const north = `Folder test north ${stamp}`;
		const south = `Folder test south ${stamp}`;
		const row = (name: string) => table.getByRole('row').filter({ hasText: name });
		const folderRow = (name: string) =>
			table.getByRole('row').filter({ has: page.getByText(name, { exact: true }) });

		// A folder, made in the list itself.
		await page.getByRole('button', { name: 'New Folder' }).click();
		await page.getByLabel('New folder name').fill(`Ops ${stamp}`);
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByText('Folder made.')).toBeVisible();
		await expect(folderRow(`Ops ${stamp}`)).toContainText('0 workflows');

		// Select a workflow and move it there.
		await page.getByLabel(`Select ${north}`, { exact: true }).check();
		const bar = page.getByRole('region', { name: 'Selected workflows' });
		await expect(bar).toContainText('1 selected');
		await bar.getByRole('button', { name: 'Move To…' }).click();
		await page
			.getByRole('dialog', { name: 'Move to Folder' })
			.getByRole('button', { name: `Ops ${stamp}` })
			.click();
		await expect(page.getByText('Moved.', { exact: true })).toBeVisible();
		await expect(folderRow(`Ops ${stamp}`)).toContainText('1 workflow');

		// Opening the folder: its title, a way back, what's in it.
		await folderRow(`Ops ${stamp}`).click();
		await expect(page).toHaveURL(/\?folder=/);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ops ${stamp}`);
		await expect(table.getByRole('link')).toHaveText([north]);

		// A subfolder, made inside it.
		await page.getByRole('button', { name: 'New Folder' }).click();
		await page.getByLabel('New folder name').fill(`Daily ${stamp}`);
		await page.getByRole('button', { name: 'Create', exact: true }).click();
		await expect(page.getByText('Folder made.').last()).toBeVisible();
		await expect(folderRow(`Daily ${stamp}`)).toBeVisible();

		// Search covers everything below where you are, saying where each is.
		const crumbs = page.getByRole('navigation', { name: 'Folders' });
		await crumbs.getByRole('button', { name: 'All workflows' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Workflows');
		await page.getByLabel('Search workflows').fill(`folder test`);
		await expect(row(north)).toContainText(`Ops ${stamp}`);
		await expect(row(south)).toContainText('No folder');
		await page.getByLabel('Search workflows').fill('');

		// The move drawer reaches subfolders; counts include them.
		await page.getByLabel(`Select ${south}`, { exact: true }).check();
		await bar.getByRole('button', { name: 'Move To…' }).click();
		await page
			.getByRole('dialog', { name: 'Move to Folder' })
			.getByRole('button', { name: `Daily ${stamp}` })
			.click();
		await expect(page.getByText('Moved.', { exact: true }).last()).toBeVisible();
		await expect(folderRow(`Ops ${stamp}`)).toContainText('2 workflows · 1 folder');

		// Dragging a row onto the breadcrumb takes it out of the folder.
		await folderRow(`Ops ${stamp}`).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Ops ${stamp}`);
		await row(north).dragTo(crumbs.getByRole('button', { name: 'All workflows' }));
		await expect(page.getByText('Moved.', { exact: true }).last()).toBeVisible();
		await expect(table.getByRole('link')).toHaveCount(0);

		// "+ Tag" tags a row; its tag filters the list.
		await crumbs.getByRole('button', { name: 'All workflows' }).click();
		await row(north).hover();
		await row(north).getByRole('button', { name: '+ Tag' }).click();
		const tagsDrawer = page.getByRole('dialog', { name: 'Tags' });
		await tagsDrawer.getByLabel('New tag').fill(`Ops tag ${stamp}`);
		await tagsDrawer.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(page.getByText('Tagged.', { exact: true })).toBeVisible();
		await tagsDrawer.getByRole('button', { name: 'Done' }).click();
		await row(north)
			.getByRole('button', { name: `Ops tag ${stamp}` })
			.click();
		await expect(page.getByText('1 match across all folders.')).toBeVisible();
		await expect(table.getByRole('link')).toHaveText([north]);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		// Unticking it in the drawer takes it off again.
		await row(north).hover();
		await row(north).getByRole('button', { name: '+ Tag' }).click();
		await tagsDrawer.getByLabel(`Ops tag ${stamp}`).uncheck();
		await expect(page.getByText('Tag removed.', { exact: true })).toBeVisible();
		await tagsDrawer.getByRole('button', { name: 'Done' }).click();
		await expect(row(north).getByRole('button', { name: `Ops tag ${stamp}` })).toHaveCount(0);

		// Deleting a folder moves what was in it up a level.
		await folderRow(`Ops ${stamp}`).click();
		page.once('dialog', (d) => void d.accept());
		await page.getByRole('button', { name: 'Delete Folder' }).click();
		await expect(page.getByText('Folder deleted.', { exact: false })).toBeVisible();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Workflows');
		await expect(folderRow(`Daily ${stamp}`)).toContainText('1 workflow');
		await expect(table.getByRole('link', { name: north })).toBeVisible();
		const list = table;

		// Tags are also changed on the workflow's own page, with a new tag.
		await list.getByRole('link', { name: `Folder test north ${stamp}` }).click();
		await expect(page.getByRole('heading', { name: `Folder test north ${stamp}` })).toBeVisible();
		// The Tags button, not chips in the header.
		await expect(page.getByRole('list', { name: 'Tags', exact: true })).toHaveCount(0);
		await page.getByRole('button', { name: 'Tags', exact: true }).click();
		const drawer = page.getByRole('dialog', { name: 'Tags' });
		await drawer.getByLabel('New tag').fill(`Flow ${stamp}`);
		await drawer.getByRole('button', { name: 'Add', exact: true }).click();
		await expect(drawer.getByRole('checkbox', { name: `Flow ${stamp}` })).toBeChecked();
		await drawer.getByRole('button', { name: 'Done' }).click();
		const tagged = page.getByRole('button', { name: 'Tags (1)' });
		await expect(tagged).toBeVisible();
		await reloadHydrated(page);
		await tagged.click();
		await expect(drawer.getByRole('checkbox', { name: `Flow ${stamp}` })).toBeChecked();
		await drawer.getByRole('checkbox', { name: `Flow ${stamp}` }).uncheck();
		await drawer.getByRole('button', { name: 'Done' }).click();
		await expect(page.getByRole('button', { name: 'Tags', exact: true })).toBeVisible();
	});

	test('workflows read organization variables', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const word = `greeting_${suffix}`;

		// Set a variable and a secret on the root organization.
		await gotoHydrated(page, '/settings/organizations');
		await page.getByRole('link', { name: 'E2E MSP' }).first().click();
		await page.getByLabel('Variable', { exact: true }).fill(word);
		await page.getByLabel('Value', { exact: true }).fill('Howdy');
		await page.getByRole('button', { name: 'Set', exact: true }).click();
		await expect(page.getByRole('list', { name: 'Variables' })).toContainText(word);
		await page.getByLabel('Variable', { exact: true }).fill(`token_${suffix}`);
		await page.getByLabel('Type', { exact: true }).selectOption('secret');
		await page.getByLabel('Value', { exact: true }).fill('super-secret-value');
		await page.getByRole('button', { name: 'Set', exact: true }).click();
		const variables = page.getByRole('list', { name: 'Variables' });
		await expect(variables).toContainText(`{{ secrets.token_${suffix} }}`);
		await expect(variables).not.toContainText('super-secret-value');

		// A workflow in that organization reads it.
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		const key = `vars-${suffix}`;
		await page.getByLabel('Name').fill(`Greeter ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		await page
			.getByRole('textbox', { name: 'Workflow YAML' })
			.fill(definition(key, `{{ vars.${word} }} {{ inputs.name }}`));
		await page.getByRole('button', { name: 'Save Draft' }).click();
		// Saved before it runs: otherwise the run can take the earlier draft.
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Problems' })).toHaveCount(0);
		await startRun(page, { inputs: '{"name": "Ada"}' });
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByLabel('Run outputs')).toContainText('"greeting": "Howdy Ada"');
	});

	test('a failed run resumes after the cause is fixed', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const flag = `flag_${suffix}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		const key = `resume-${suffix}`;
		await page.getByLabel('Name').fill(`Greeter ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		await page
			.getByRole('textbox', { name: 'Workflow YAML' })
			.fill(definition(key, `{{ vars.${flag}.upper() }} {{ inputs.name }}`));
		await page.getByRole('button', { name: 'Save Draft' }).click();
		// Saved before it runs: otherwise the run can take the earlier draft.
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Problems' })).toHaveCount(0);
		await startRun(page, { inputs: '{"name": "Bo"}' });
		await expect(page.getByText('Failed').first()).toBeVisible({ timeout: 20_000 });

		// Fix the cause (the variable is missing), then resume.
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as { id: string; name: string }[];
		const root = orgs.find((o) => o.name === 'E2E MSP')!;
		const set = await api.put(`/api/v1/orgs/${root.id}/variables/${flag}`, {
			data: { type: 'string', value: 'hey' }
		});
		expect(set.status()).toBe(204);
		await api.dispose();
		await page.getByRole('button', { name: 'Resume' }).click();
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByLabel('Run outputs')).toContainText('"greeting": "HEY Bo"');

		await gotoHydrated(page, '/runs?status=succeeded');
		await expect(page.getByRole('list', { name: 'Runs' })).toContainText(`Greeter ${key}`);
	});

	test('a script step opens on the canvas', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `script-step-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Script step ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Script step ${key}`);

		// Its own Timeout (runner wait included) stands in for the common one.
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Run script/ }).click();
		const settings = page.getByLabel('Step settings');
		await expect(settings).toContainText('Run a library script');
		await expect(settings.getByLabel('Timeout')).toHaveCount(1);
		await expect(settings).toContainText('Waiting for a runner included');
	});

	test('build steps with the visual editor', async ({ browser }) => {
		// A long one: steps, branches, outputs, both directions, a test run.
		test.setTimeout(90_000);
		const page = await signIn(browser);
		const key = `visual-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Visual ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Visual ${key}`);

		// The starter's step is a card; add an If after it.
		await expect(page.getByRole('button', { name: 'Step greet, Transform' })).toBeVisible();
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		// The long list of steps scrolls inside the side panel: the page
		// doesn't grow (or scroll away from the canvas).
		await expect(page.getByRole('menu', { name: 'Step types' })).toBeVisible();
		await expect
			.poll(() => page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight))
			.toBeLessThanOrEqual(0);
		await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0);
		await page.getByRole('menuitem', { name: /^If/ }).click();
		const settings = page.getByLabel('Step settings');
		await expect(settings).toContainText('Branch on a condition.');
		// The code editor completes names inside {{ }} (closing them as you go).
		const condition = settings.getByRole('textbox', { name: 'Condition' });
		await condition.click();
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.press('Delete');
		await page.keyboard.type('{{ inputs.na');
		await page.getByRole('option', { name: /inputs\.name/ }).click();
		await expect(condition).toHaveText('{{ inputs.name}}');
		await page.keyboard.type(" == 'Ada' ");
		await expect(condition).toHaveText("{{ inputs.name == 'Ada' }}");
		await condition.blur();

		// Inside Then: a transform that reads the first step, completed.
		await page.getByRole('button', { name: 'Add a step at the start of Then' }).click();
		await page.getByRole('menuitem', { name: /^Transform/ }).click();
		await settings.getByLabel('Step id').fill('cheer');
		await settings.getByLabel('Step id').blur();
		const output = settings.getByRole('textbox', { name: 'Output' });
		await output.click();
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.press('Delete');
		await page.keyboard.type('{{ steps.gr');
		await page.getByRole('option', { name: /steps\.greet\.output/ }).click();
		// A broken expression is flagged inline, with the server's message.
		await page.keyboard.type(' | ');
		const problem = settings.locator('.cm-lintRange-error');
		await expect(problem).toHaveCount(1);
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.press('Delete');
		await output.fill('{{ steps.greet.output ~ "!" }}');
		await expect(problem).toHaveCount(0);
		await output.blur();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		// The canvas can flow left to right instead; the same steps show.
		// One button in the canvas's controls flips it.
		await page.getByRole('button', { name: 'Lay Out Left to Right' }).click();
		const ttb = page.getByRole('button', { name: 'Lay Out Top to Bottom' });
		await expect(ttb).toBeVisible();
		await expect(page.getByRole('button', { name: 'Step cheer, Transform' })).toBeAttached();
		await ttb.click();
		await expect(page.getByRole('button', { name: 'Lay Out Left to Right' })).toBeVisible();

		// The minimap hides and shows, and stays hidden after a reload.
		const minimap = page.getByRole('button', { name: 'Minimap' });
		const map = page.locator('.svelte-flow__minimap');
		await expect(minimap).toHaveAttribute('aria-pressed', 'true');
		await expect(map).toBeVisible();
		await minimap.click();
		await expect(minimap).toHaveAttribute('aria-pressed', 'false');
		await expect(map).toHaveCount(0);
		await reloadHydrated(page);
		await expect(minimap).toHaveAttribute('aria-pressed', 'false');
		await expect(map).toHaveCount(0);
		await minimap.click();
		await expect(map).toBeVisible();

		// Double-clicking the empty canvas zooms in (Shift zooms out); a
		// double-click on a step doesn't.
		const viewport = page.locator('.svelte-flow__viewport');
		const zoom = async () =>
			Number(/scale\(([\d.]+)\)/.exec((await viewport.getAttribute('style')) ?? '')?.[1]);
		const pane = page.locator('.svelte-flow__pane');
		const paneBox = (await pane.boundingBox())!;
		const empty = { x: 24, y: Math.round(paneBox.height / 2) };
		const before = await zoom();
		await page.getByRole('button', { name: 'Step cheer, Transform' }).dblclick();
		await page.waitForTimeout(300);
		expect(await zoom()).toBe(before);
		await pane.dblclick({ position: empty });
		await expect.poll(zoom).toBeGreaterThan(before);
		const zoomed = await zoom();
		await pane.dblclick({ position: empty, modifiers: ['Shift'] });
		await expect.poll(zoom).toBeLessThan(zoomed);

		// Design and Code switch at the canvas's top right.
		const canvasModes = page.getByRole('radiogroup', { name: 'Canvas' });
		await expect(canvasModes.getByRole('radio', { name: 'Design' })).toHaveAttribute(
			'aria-checked',
			'true'
		);

		// Finish edits what the workflow returns.
		const finish = page.getByRole('button', { name: /^Finish: .*Edit outputs$/ });
		await finish.click();
		const outputs = page.getByLabel('Outputs');
		await outputs.getByRole('button', { name: 'Add Output' }).click();
		// Its value editor has loaded before the rename (it must follow it).
		await expect(outputs.getByRole('textbox', { name: 'Output output_2' })).toBeVisible();
		const name = outputs.getByLabel('Output 2 name');
		await name.fill('loud');
		await name.blur();
		const value = outputs.getByRole('textbox', { name: 'Output loud' });
		await value.click();
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.type('{{ steps.greet.output | upper }}');
		await value.blur();
		await expect(finish).toHaveAccessibleName(/loud/);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();

		// The YAML view shows the same document.
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: if');
		await expect(yaml).toContainText('id: cheer');
		await expect(yaml).toContainText('loud: "{{ steps.greet.output | upper }}"');

		await startRun(page, { inputs: '{"name": "Ada"}' });
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByRole('list', { name: 'Steps' })).toContainText('cheer');
	});

	test('triggered runs act as a chosen service account', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const bot = `Runner ${suffix}`;
		await gotoHydrated(page, '/settings/service-accounts');
		await page.getByRole('button', { name: 'New Service Account' }).click();
		await page.getByRole('dialog').getByLabel('Name', { exact: true }).fill(bot);
		await page.getByRole('button', { name: 'Create Service Account' }).click();
		await expect(page.getByRole('heading', { name: bot })).toBeVisible();

		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		const key = `runas-${suffix}`;
		await page.getByLabel('Name').fill(`Greeter ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Greeter ${key}`);

		await openMore(page, 'Runs As…');
		await page.getByLabel('Service account').selectOption({ label: bot });
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Triggered runs now act as that account.')).toBeVisible();
		await reloadHydrated(page);
		await openMore(page, 'Runs As…');
		await expect(page.getByLabel('Service account')).toHaveValue(/.+/);
		await expect(page.getByLabel('Service account').locator('option:checked')).toHaveText(bot);
	});

	test('an approval waits for a decision', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `approve-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Approve ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		await page.getByRole('textbox', { name: 'Workflow YAML' }).fill(`apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: ${key}, name: Approve ${key} }
spec:
  steps:
    - id: ask
      type: approval
      title: "Buy licenses for ${key}?"
      approvers: [role:owner]
  outputs:
    decision: "{{ steps.ask.output.decision }}"
    comment: "{{ steps.ask.output.comment }}"
`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await startRun(page);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Run');
		const run = page.url();
		await expect(page.getByText('Waiting').first()).toBeVisible({ timeout: 20_000 });

		await openFromMenu(page, 'Approvals');
		const card = page.getByRole('region', { name: 'Waiting for you' });
		await expect(card).toContainText(`Buy licenses for ${key}?`);
		await card.getByLabel('Comment (optional)').last().fill('Go ahead');
		await card.getByRole('button', { name: 'Approve' }).last().click();
		await expect(page.getByText('Approved.')).toBeVisible();

		await gotoHydrated(page, run);
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByLabel('Run outputs')).toContainText('"decision": "approved"');
		await expect(page.getByLabel('Run outputs')).toContainText('"comment": "Go ahead"');
	});

	test('a template becomes a draft, with its form', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByRole('link', { name: 'Start From a Template Instead' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Templates');
		await page.getByRole('link', { name: /Request and notify/ }).click();
		await page.getByLabel('Name').fill(`Requests ${suffix}`);
		await page.getByLabel('Who to tell').fill('everyone');
		await page.getByRole('button', { name: 'Create Draft' }).click();
		await expect(
			page.getByText('user:<id>, team:<id> or role:<key>, comma-separated').last()
		).toBeVisible();
		await page.getByLabel('Who to tell').fill('role:admin');
		await page.getByRole('button', { name: 'Create Draft' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Requests ${suffix}`);
		// Its form is there to fill in once the workflow is published.
		await gotoHydrated(page, '/forms');
		await expect(page.getByRole('link', { name: 'Request', exact: true }).first()).toBeVisible();
	});

	test('a workflow saved as a template can be used again', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Original ${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Original ${suffix}`);
		await openMore(page, 'Save as Template…');
		await page.getByLabel('Template name').fill(`Reusable ${suffix}`);
		await page.getByRole('button', { name: 'Save as Template', exact: true }).click();
		await expect(page.getByText(`Saved as the template “Reusable ${suffix}”`)).toBeVisible();

		await gotoHydrated(page, '/workflows/templates');
		await page.getByRole('link', { name: new RegExp(`Reusable ${suffix}`) }).click();
		await page.getByLabel('Name').fill(`Copy ${suffix}`);
		await page.getByRole('button', { name: 'Create Draft' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Copy ${suffix}`);

		await gotoHydrated(page, '/workflows/templates');
		await page.getByRole('button', { name: `Delete Reusable ${suffix}` }).click();
		await expect(page.getByText('Template deleted.')).toBeVisible();
		await expect(page.getByRole('link', { name: new RegExp(`Reusable ${suffix}`) })).toHaveCount(0);
	});

	test('expressions preview with the last run', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `preview-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Preview ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Preview ${key}`);

		// Before any run, there's nothing to preview with.
		await page.getByRole('button', { name: 'Step greet, Transform' }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByRole('button', { name: 'Preview with the Last Run' }).click();
		await expect(settings.getByRole('status')).toContainText('Run it once (a test run is enough)');

		// A test run, then the preview uses its data.
		await startRun(page, { inputs: '{"name": "Ada"}' });
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await goBackHydrated(page);
		await page.getByRole('button', { name: 'Step greet, Transform' }).click();
		await settings.getByRole('button', { name: 'Preview with the Last Run' }).click();
		await expect(settings.getByLabel('Preview')).toHaveText('Hello Ada');

		// A longer template can be edited in a large editor; closing it keeps
		// what was typed there.
		await settings.getByRole('button', { name: 'Expand Output' }).click();
		const dialog = page.getByRole('dialog', { name: 'Output' });
		const large = dialog.getByRole('textbox', { name: 'Output (expanded)' });
		await expect(large).toBeFocused();
		await page.keyboard.press('ControlOrMeta+End');
		await page.keyboard.type('!');
		await dialog.getByRole('button', { name: 'Done' }).click();
		await expect(dialog).toHaveCount(0);
		await expect(settings.getByRole('textbox', { name: 'Output' })).toHaveText(/!$/);
		await settings.getByRole('button', { name: 'Preview with the Last Run' }).click();
		await expect(settings.getByLabel('Preview')).toHaveText('Hello Ada!');
	});

	test('the large editor is one standard size, whatever it opens from', async ({ browser }) => {
		const page = await signIn(browser);
		await page.setViewportSize({ width: 1440, height: 900 });
		const key = `expand-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Expand ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		// Forty lines, escaped onto one YAML line (the editor indents typed
		// block scalars).
		const long = Array.from({ length: 40 }, (_, i) => `line ${i}`).join('\\n');
		await page.getByRole('textbox', { name: 'Workflow YAML' }).fill(`apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: ${key}, name: Expand ${key} }
spec:
  steps:
    - { id: short, type: transform, output: "hi" }
    - { id: long, type: transform, output: "${long}" }
`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await page.getByRole('radio', { name: 'Design' }).click();

		const settings = page.getByLabel('Step settings');
		const dialog = page.getByRole('dialog', { name: 'Output' });
		const sizeFrom = async (step: string) => {
			await page.getByRole('button', { name: `Step ${step}, Transform` }).click();
			await settings.getByRole('button', { name: 'Expand Output' }).click();
			await expect(dialog.getByRole('textbox', { name: 'Output (expanded)' })).toBeFocused();
			const box = await dialog.boundingBox();
			await dialog.getByRole('button', { name: 'Done' }).click();
			await expect(dialog).toHaveCount(0);
			return box!;
		};
		// A one-line field and a forty-line one open the same large editor.
		const small = await sizeFrom('short');
		const large = await sizeFrom('long');
		expect(large.width).toBeCloseTo(small.width, 0);
		expect(large.height).toBeCloseTo(small.height, 0);
		// Near the whole screen: 75rem wide, 85% of the height.
		expect(small.width).toBeCloseTo(1200, 0);
		expect(small.height).toBeCloseTo(900 * 0.85, 0);
	});

	test('a run can be run again from a step', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `rerun-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Rerun ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		await page.getByRole('textbox', { name: 'Workflow YAML' }).fill(`apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: ${key}, name: Rerun ${key} }
spec:
  inputs: { type: object, properties: { name: { type: string } } }
  steps:
    - { id: first, type: transform, output: "first {{ inputs.name }}" }
    - { id: second, type: transform, output: "{{ steps.first.output }}!" }
    # Still running after \`second\`: opening it must survive the live updates.
    - { id: pause, type: wait, duration: 1s }
  outputs: { result: "{{ steps.second.output }}" }
`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await startRun(page, { inputs: '{"name": "Ada"}' });
		const steps = page.getByRole('list', { name: 'Steps' });
		const second = steps.getByRole('listitem').filter({
			has: page.getByText('second', { exact: true })
		});
		await expect(second).toBeVisible({ timeout: 20_000 });
		await second.getByText('second', { exact: true }).click();
		await expect(page.getByLabel('Run outputs')).toContainText('"result": "first Ada!"', {
			timeout: 20_000
		});
		const firstRun = page.url();

		await second.getByRole('button', { name: 'Run Again From Here' }).click();
		await expect(page).not.toHaveURL(firstRun);
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByLabel('Run outputs')).toContainText('"result": "first Ada!"');
	});

	test('an integration action is picked by integration, then action', async ({ browser }) => {
		const suffix = Date.now().toString(36);
		// Two integrations: one with enough actions to search, one with one.
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		expect((await signInApi(api, ownerEmail, ownerPassword)).ok()).toBe(true);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as { id: string }[];
		const many = Array.from(
			{ length: 10 },
			(_, n) => `  /things${n}:
    get:
      operationId: listThings${n}
      summary: List things ${n}
      responses: { "200": { description: ok } }
`
		).join('');
		const specs = {
			[`rmm-${suffix}`]: `openapi: 3.0.3
info: { title: "RMM ${suffix}", version: "1.0" }
servers: [{ url: "https://rmm.example.com/v1" }]
paths:
${many}  /devices/{id}/reboot:
    post:
      operationId: rebootDevice
      summary: Reboot a device
      parameters: [{ name: id, in: path, required: true, schema: { type: string } }]
      responses: { "202": { description: queued } }
`,
			[`psa-${suffix}`]: `openapi: 3.0.3
info: { title: "PSA ${suffix}", version: "1.0" }
servers: [{ url: "https://psa.example.com/v1" }]
paths:
  /tickets:
    get:
      operationId: listTickets
      summary: List tickets
      responses: { "200": { description: ok } }
`
		};
		for (const [key, spec] of Object.entries(specs)) {
			const imported = await api.post('/api/v1/integrations', {
				data: { orgId: orgs[0].id, key, spec }
			});
			expect(imported.status(), await imported.text()).toBe(201);
		}
		await api.dispose();

		const page = await signIn(browser);
		const key = `pick-${suffix}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Pick ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Pick ${key}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Integration action/ }).click();
		const settings = page.getByLabel('Step settings');
		await settings.getByLabel('Step id').fill('call');
		await settings.getByLabel('Step id').blur();
		const integration = settings.getByLabel('Integration', { exact: true });
		const action = settings.getByLabel('Action', { exact: true });
		// No integration yet: no action to pick.
		await expect(action).toBeDisabled();

		// The bigger integration's actions are searchable.
		await integration.selectOption({ label: `RMM ${suffix}` });
		await expect(action).toBeEnabled();
		await expect(action.locator('option')).toHaveCount(12);
		await settings.getByRole('searchbox', { name: 'Search actions' }).fill('reboot');
		await expect(action.locator('option')).toHaveText(['Choose an action…', 'Reboot a device']);
		await action.selectOption({ label: 'Reboot a device' });
		await expect(settings).toContainText('POST /devices/{id}/reboot');

		// Another integration clears the action that isn't its own; the
		// small one has no search box.
		await integration.selectOption({ label: `PSA ${suffix}` });
		await expect(action).toHaveValue('');
		await expect(settings.getByRole('searchbox', { name: 'Search actions' })).toHaveCount(0);
		await expect(action.locator('option')).toHaveText(['Choose an action…', 'List tickets']);
		await action.selectOption({ label: 'List tickets' });
		await expect(settings).toContainText('GET /tickets');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText(`action: psa-${suffix}/listTickets`);
		// The reboot action's blank inputs went with it.
		await expect(yaml).not.toContainText('id: ""');

		// Opened again, the saved step shows its integration and action.
		await reloadHydrated(page);
		await page.getByRole('radio', { name: 'Design' }).click();
		await page.getByRole('button', { name: 'Step call, Integration action' }).click();
		await expect(integration).toHaveValue(`psa-${suffix}`);
		await expect(action).toHaveValue(`psa-${suffix}/listTickets`);
	});

	test('a GraphQL step is added in the visual editor', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `gql-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`GraphQL ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`GraphQL ${key}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^GraphQL request/ }).click();
		const settings = page.getByLabel('Step settings');
		await expect(settings).toContainText(
			'Query or change data through a GraphQL API: one added under Integrations'
		);
		const replace = async (name: string, text: string) => {
			const field = settings.getByRole('textbox', { name });
			await field.click();
			await page.keyboard.press('ControlOrMeta+a');
			await page.keyboard.press('Delete');
			await page.keyboard.type(text);
			await field.blur();
		};
		await replace('Endpoint URL', 'https://api.example.com/graphql');
		await replace('Query', '{ viewer { login } }');
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: graphql.request');
		await expect(yaml).toContainText('url: https://api.example.com/graphql');
		await expect(yaml).toContainText('viewer { login }');
	});

	test('a feed step is added in the visual editor', async ({ browser }) => {
		const page = await signIn(browser);
		const key = `feed-${Date.now().toString(36)}`;
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Feed ${key}`);
		await page.getByLabel('Key', { exact: true }).fill(key);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Feed ${key}`);
		await page.getByRole('button', { name: 'Add a step after greet' }).click();
		await page.getByRole('menuitem', { name: /^Read a feed/ }).click();
		const settings = page.getByLabel('Step settings');
		await expect(settings).toContainText('Get the items of an RSS, Atom or JSON feed.');
		const url = settings.getByRole('textbox', { name: 'Feed URL' });
		await url.click();
		await page.keyboard.press('ControlOrMeta+a');
		await page.keyboard.press('Delete');
		await page.keyboard.type('https://vendor.example.com/advisories.xml');
		await url.blur();
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await page.getByRole('radio', { name: 'Code' }).click();
		const yaml = page.getByRole('textbox', { name: 'Workflow YAML' });
		await expect(yaml).toContainText('type: feed.read');
		await expect(yaml).toContainText('url: https://vendor.example.com/advisories.xml');
	});
});
