import { expect, test } from '@playwright/test';
import { apiAs, signInPage } from '@usehuxley/e2e';

// Full-stack: needs the API and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

test.describe('engine project pack', () => {
	test.skip(!ownerEmail || !ownerPassword || !apiUrl, 'needs E2E_EMAIL, E2E_PASSWORD and the API');

	test('a project is packed with what its workflow needs, and the pack downloads', async ({
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await apiAs(ownerEmail, ownerPassword);
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const orgId = orgs.find((o) => o.parentId === null)!.id;
		const made = await api.post('/api/v1/engine-projects', {
			data: { orgId, key: `pk-${stamp}`, name: `Packing ${stamp}`, description: 'New starters' }
		});
		expect(made.status(), await made.text()).toBe(201);
		const projectId = ((await made.json()) as { id: string }).id;

		// A script and a snippet in no project, which the project's workflow uses.
		const script = `make-user-${stamp}`;
		const snippet = `welcome-${stamp}`;
		const workflow = `onboard-${stamp}`;
		let res = await api.post('/api/v1/scripts', {
			data: {
				orgId,
				script: {
					key: script,
					name: `Make user ${stamp}`,
					language: 'pwsh',
					source: 'Write-Output hi'
				}
			}
		});
		expect(res.status(), await res.text()).toBe(201);
		res = await api.post('/api/v1/snippets', {
			data: {
				orgId,
				snippet: { key: snippet, name: `Welcome ${stamp}`, format: 'text', content: 'Hello' }
			}
		});
		expect(res.status(), await res.text()).toBe(201);
		res = await api.post('/api/v1/workflows', {
			data: {
				orgId,
				projectId,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: workflow, name: `Onboard ${stamp}` },
					spec: {
						steps: [
							{ id: 'make', type: 'script', script },
							{
								id: 'say',
								type: 'transform',
								output: `{{ snippet('${snippet}') }} {{ vars.helpdesk_${stamp} }}`
							}
						]
					}
				}
			}
		});
		expect(res.status(), await res.text()).toBe(201);
		// Two knowledge pages, which go with the project.
		for (const [slug, title, body] of [
			['overview', 'Overview', '# New starters\n\nWhat this project is for.\n'],
			['conventions', `Conventions ${stamp}`, '- Keys are kebab-case\n']
		]) {
			res = await api.post(`/api/v1/engine-projects/${projectId}/pages`, {
				data: { slug, title, body }
			});
			expect(res.status(), await res.text()).toBe(201);
		}
		// A client organization to install the pack in.
		res = await api.post('/api/v1/orgs', {
			data: { parentId: orgId, kind: 'client', name: `Pack client ${stamp}` }
		});
		expect(res.status(), await res.text()).toBe(201);
		const clientId = ((await res.json()) as { id: string }).id;

		const page = await (await browser.newContext({ acceptDownloads: true })).newPage();
		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto(`/engine/projects/${projectId}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await page.getByRole('tablist', { name: 'Project' }).getByRole('tab', { name: 'Pack' }).click();
		await expect(page).toHaveURL(/\?tab=pack$/);

		// Details start from the project.
		await expect(page.getByLabel('Pack key')).toHaveValue(new RegExp(`/pk-${stamp}$`));
		await expect(page.getByLabel('Pack name')).toHaveValue(`Packing ${stamp}`);
		await expect(page.getByLabel('Version')).toHaveValue('0.1.0');
		await expect(page.getByLabel('Description')).toHaveValue('New starters');
		// The project and its pages go too, unless unticked.
		const withProject = page.getByRole('checkbox', {
			name: 'Include project and knowledge pages'
		});
		await expect(withProject).toBeChecked();
		await expect(page.getByText('its 2 knowledge pages')).toBeVisible();

		// The workflow, and what it needs, flagged and ticked.
		const workflows = page.getByRole('region', { name: 'Workflows' });
		await expect(workflows).toContainText(`Onboard ${stamp}`);
		await expect(workflows).toContainText('In this project');
		const scripts = page.getByRole('region', { name: 'Scripts' });
		await expect(scripts).toContainText(`Make user ${stamp}`);
		await expect(scripts).toContainText('In no project');
		await expect(scripts).toContainText(`Needed by workflow ${workflow}`);
		const snippets = page.getByRole('region', { name: 'Snippets' });
		await expect(snippets).toContainText(`Welcome ${stamp}`);
		await expect(snippets).toContainText(`Needed by workflow ${workflow}`);
		for (const name of [
			`Include workflow Onboard ${stamp}`,
			`Include script Make user ${stamp}`,
			`Include snippet Welcome ${stamp}`
		]) {
			await expect(page.getByRole('checkbox', { name })).toBeChecked();
		}

		// What the installer needs to know.
		const warnings = page.getByRole('region', { name: 'Before you download' });
		await expect(warnings).toContainText(`vars.helpdesk_${stamp}`);
		// Unticking something the workflow needs says so.
		await page.getByRole('checkbox', { name: `Include snippet Welcome ${stamp}` }).uncheck();
		await expect(warnings).toContainText(`Needed but not ticked: snippet Welcome ${stamp}`);
		await page.getByRole('checkbox', { name: `Include snippet Welcome ${stamp}` }).check();
		await expect(warnings).not.toContainText('Needed but not ticked');

		const download = page.waitForEvent('download');
		await page.getByRole('button', { name: 'Download Pack' }).click();
		const file = await download;
		expect(file.suggestedFilename()).toMatch(new RegExp(`-pk-${stamp}-0\\.1\\.0\\.hxpack$`));
		const stream = await file.createReadStream();
		const chunks: Buffer[] = [];
		for await (const chunk of stream) chunks.push(chunk as Buffer);
		const bytes = Buffer.concat(chunks);
		// A zip with the workflow, the script and the snippet.
		expect(bytes.subarray(0, 2).toString()).toBe('PK');
		for (const path of [
			`workflows/${workflow}.yaml`,
			`scripts/${script}.ps1`,
			`snippets/${snippet}.yaml`,
			'knowledge/01-overview.md',
			'knowledge/02-conventions.md'
		]) {
			expect(bytes.includes(path), path).toBe(true);
		}

		// Uploading it is reviewed like any pack (here, where its items are
		// already: conflicts).
		const upload = async (org: string) => {
			await page.goto(`/settings/packs?org=${org}`);
			await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
			await page.getByLabel('Pack file').setInputFiles({
				name: file.suggestedFilename(),
				mimeType: 'application/octet-stream',
				buffer: bytes
			});
			await page.getByRole('button', { name: 'Review', exact: true }).click();
		};
		await upload(orgId);
		const review = page.getByTestId('pack-review');
		await expect(review).toContainText(`/pk-${stamp}`);
		await expect(review).toContainText('Conflict');
		await expect(review).toContainText(workflow);

		// In the client organization: the project is made, with its pages.
		await upload(clientId);
		await expect(review).not.toContainText('Conflict');
		const project = review.getByRole('group', { name: 'Engine project' });
		await expect(project).toContainText(`Makes the project Packing ${stamp}`);
		const pages = project.getByRole('list', { name: 'Knowledge pages' });
		await expect(pages.getByRole('listitem')).toHaveCount(2);
		await expect(pages).toContainText('Knowledge page Overview');
		await expect(pages).toContainText(`Knowledge page Conventions ${stamp}`);
		await project.getByRole('button', { name: 'View knowledge page overview' }).click();
		await expect(page.getByRole('dialog')).toContainText('What this project is for.');
		await page.keyboard.press('Escape');
		await review.getByRole('button', { name: 'Install', exact: true }).click();
		await expect(page.getByRole('status').filter({ hasText: 'Installed' })).toContainText(
			`/pk-${stamp} 0.1.0`
		);

		const there = (await (await api.get(`/api/v1/engine-projects?orgId=${clientId}`)).json()) as {
			id: string;
			key: string;
			counts: { workflows: number };
		}[];
		const installed = there.find((p) => p.key === `pk-${stamp}`)!;
		expect(installed.counts.workflows).toBe(1);
		await page.goto(`/engine/projects/${installed.id}?tab=knowledge`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await expect(page.getByText(`Conventions ${stamp}`).first()).toBeVisible();
		await expect(page.getByText('What this project is for.').first()).toBeVisible();
	});
});
