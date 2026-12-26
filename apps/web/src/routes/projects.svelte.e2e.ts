import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-056): a project template is built in Settings, a project
// is created from it with a task assigned, and a milestone is reached.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

test.describe('projects', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the service desk is off in this run');

	test('a project from a template built on the Desk', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await api.put('/api/v1/modules/projects', { data: { enabled: true } });
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = `Prj ${stamp}`;
		await api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: client } });
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await expect(page).toHaveURL('/');

		// The template: one phase with a task, and a milestone.
		await openFromMenu(page, 'Project Templates');
		await page.getByRole('link', { name: 'New Template' }).click();
		await page.getByLabel('Template name').fill(`Rollout ${stamp}`);
		const phase = page.getByRole('group', { name: 'Phase 1' });
		await phase.getByLabel('Phase name').fill('Install');
		await phase.getByLabel('Budget hours').fill('8');
		await phase.getByRole('button', { name: 'Add a Task' }).click();
		await phase.getByLabel('Task', { exact: true }).fill(`Install agents ${stamp}`);
		await phase.getByLabel('Hours', { exact: true }).fill('8');
		await phase.getByRole('button', { name: 'Add a QC Item' }).click();
		await phase.getByLabel('QC item', { exact: true }).fill('Agents reporting in');
		await page.getByRole('button', { name: 'Add a Milestone' }).click();
		await page.getByLabel('Milestone', { exact: true }).fill(`Go live ${stamp}`);
		await page.getByLabel('Days after start').fill('7');
		await page.getByRole('button', { name: 'Save Template' }).click();
		await expect(page.getByRole('link', { name: `Rollout ${stamp}` })).toBeVisible();
		// The templates are searched as you type.
		await gotoHydrated(page, '/projects/templates');
		const templates = page.getByRole('list', { name: 'Templates' });
		await page.getByLabel('Search templates').fill(`Rollout ${stamp}`);
		await expect(page).toHaveURL(/[?&]q=Rollout/);
		await expect(templates.getByRole('listitem')).toHaveCount(1);
		await page.getByLabel('Search templates').fill(`Nothing ${stamp}`);
		await expect(page.getByText('No templates match')).toBeVisible();

		// The project, with the task assigned to the owner.
		await gotoHydrated(page, '/projects/new');
		await page.getByLabel('Client').selectOption({ label: client });
		await page.getByLabel('Name', { exact: true }).fill(`Rollout for ${stamp}`);
		await page.getByLabel('Template').selectOption({ label: `Rollout ${stamp}` });
		await page.getByLabel(`Install agents ${stamp}`).selectOption({ label: 'E2E User' });
		await page.getByRole('button', { name: 'Create Project' }).click();
		await expect(page.getByRole('heading', { name: `Rollout for ${stamp}` })).toBeVisible();
		await expect(page.getByLabel('Budget used')).toHaveText('0 of 8 hours');
		const tasks = page.getByRole('list', { name: 'Install tasks' });
		await expect(tasks.getByRole('listitem')).toContainText(`Install agents ${stamp}`);
		await expect(tasks.getByRole('listitem')).toContainText('E2E User');
		await page.getByRole('button', { name: `Mark Go live ${stamp} reached` }).click();
		await expect(
			page.getByRole('list', { name: 'Milestones' }).getByRole('listitem')
		).toContainText('Reached');
		// Dates on the task put it on the timeline; the board shows it to do.
		await tasks.getByText(/^Edit /).click();
		await tasks.getByLabel('Starts').fill('2030-01-07');
		await tasks.getByLabel('Due').fill('2030-01-09');
		await tasks.getByRole('button', { name: 'Save Task' }).click();
		await expect(tasks.getByRole('listitem')).toContainText('2030-01-07 → 2030-01-09');

		// Phases: one added, moved first and renamed; the task moved into it;
		// then the phase removed, which keeps the task.
		const phases = page.getByRole('list', { name: 'Phases' });
		await page.getByLabel('New phase').fill('Handover');
		await page.getByRole('button', { name: 'Add Phase' }).click();
		await expect(phases.getByRole('listitem')).toHaveCount(2);
		await page.getByRole('button', { name: 'Move Handover up' }).click();
		await expect(phases.getByRole('listitem').first()).toHaveAccessibleName('Phase Handover');
		const handover = phases.getByRole('listitem', { name: 'Phase Handover' });
		await handover.getByLabel('Name').fill('Wrap-up');
		await handover.getByRole('button', { name: 'Save' }).click();
		await expect(phases.getByRole('listitem').first()).toHaveAccessibleName('Phase Wrap-up');
		// (Its edit form is still open from the dates.)
		await tasks.getByLabel('Phase').selectOption({ label: 'Wrap-up' });
		await tasks.getByRole('button', { name: 'Save Task' }).click();
		await expect(page.getByRole('list', { name: 'Wrap-up tasks' })).toContainText(
			`Install agents ${stamp}`
		);
		page.once('dialog', (d) => d.accept());
		await page.getByRole('button', { name: 'Remove Wrap-up' }).click();
		await expect(phases.getByRole('listitem')).toHaveCount(1);
		await expect(page.getByRole('list', { name: 'Other tasks' })).toContainText(
			`Install agents ${stamp}`
		);

		// QC: the template's item holds up completing the project until it's
		// checked off; checking it records who did it, with a note.
		const status = page.locator('form[action="?/status"]');
		await status.getByLabel('Status').selectOption({ label: 'Completed' });
		await status.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('alert')).toContainText('1 QC item still to check');
		await page.getByLabel('New QC item').fill('Client walkthrough done');
		await page.getByRole('button', { name: 'Add QC Item' }).click();
		await expect(page.getByLabel('QC progress')).toContainText('0 of 2 checked');
		const qc = page.getByRole('list', { name: 'Install QC items' });
		await qc.getByLabel('Note for Agents reporting in').fill('All 12 online');
		await qc.getByRole('button', { name: 'Check off Agents reporting in' }).click();
		await expect(qc.getByRole('listitem', { name: 'Agents reporting in' })).toContainText(
			'by E2E User'
		);
		await expect(qc).toContainText('Note: All 12 online');
		await expect(page.getByLabel('QC progress')).toContainText('1 of 2 checked');
		await expect(page.getByRole('list', { name: 'Whole project QC items' })).toContainText(
			'Client walkthrough done'
		);
		await page
			.getByRole('navigation', { name: 'Views' })
			.getByRole('link', { name: 'Board', exact: true })
			.click();
		await expect(page.getByRole('region', { name: 'To do column' })).toContainText(
			`Install agents ${stamp}`
		);
		await page.getByRole('link', { name: 'Timeline', exact: true }).click();
		await expect(
			page
				.getByRole('figure', { name: 'Timeline' })
				.getByRole('link', { name: `Install agents ${stamp}` })
		).toBeVisible();

		// The calendar: the task starts on the 7th and is due on the 9th.
		await page.getByRole('link', { name: 'Calendar', exact: true }).click();
		await page.getByRole('link', { name: 'Next month' }).waitFor();
		await gotoHydrated(page, `${page.url().split('?')[0]}?view=calendar&month=2030-01`);
		await expect(page.getByRole('list', { name: 'On 2030-01-07' })).toContainText(
			`Install agents ${stamp}`
		);
		await expect(page.getByRole('list', { name: 'On 2030-01-09' })).toContainText(
			`Due: Install agents ${stamp}`
		);

		// A scope change, drafted and submitted.
		await page.getByLabel('Change', { exact: true }).fill(`Extra site ${stamp}`);
		await page.getByLabel('Hours (+/−)').fill('4');
		await page.getByRole('button', { name: 'Draft Scope Change' }).click();
		const scope = page.getByRole('list', { name: 'Scope Changes' });
		await expect(scope.getByRole('listitem')).toContainText('Draft');
		await page.getByRole('button', { name: 'Submit scope change 1' }).click();
		await expect(scope.getByRole('listitem')).toContainText('Waiting for the client');

		// A status report, written and shared.
		await page.getByLabel('Write a report').fill(`Agents going in ${stamp}.`);
		await page.getByRole('button', { name: 'Save Report' }).click();
		const report = page.getByRole('article', { name: /^Status report/ });
		await expect(report).toContainText(`Agents going in ${stamp}.`);
		await report.getByRole('button', { name: 'Share with the Client' }).click();
		await expect(report).toContainText('Shared with the client');

		await gotoHydrated(page, '/projects');
		await expect(page.getByRole('link', { name: `Rollout for ${stamp}` })).toBeVisible();
		// Searching and filtering, kept in the address.
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const projects = page.getByRole('list', { name: 'Projects' });
		await page.getByLabel('Search projects').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await expect(projects.getByRole('listitem')).toHaveCount(1);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Completed' }).click();
		await expect(page.getByText('No projects match')).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByLabel('Search projects')).toHaveValue(stamp);
		await expect(page.getByRole('button', { name: 'Status: Completed' })).toBeVisible();
		await page.getByRole('button', { name: 'Status: Completed' }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Active' }).click();
		await expect(page).toHaveURL(/[?&]status=active/);
		await expect(projects.getByRole('link', { name: `Rollout for ${stamp}` })).toBeVisible();

		// Capacity: the task's 8 hours fall in the week of 7 January 2030.
		await openFromMenu(page, 'Capacity');
		await gotoHydrated(page, '/projects/capacity?from=2030-01-07');
		const row = page
			.getByRole('row')
			.filter({ has: page.getByRole('rowheader', { name: /E2E User/ }) });
		await expect(row.getByRole('cell').first()).toContainText('8 project');
	});
});
