import { expect, request, test } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';

// Full-stack (sc-245): a support ticket is related to the client's project
// from the ticket's Project section, shows under the project's Related
// Tickets, and is removed from it again.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

test.describe('tickets and projects', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the service desk is off in this run');

	test('a ticket is related to a project and listed there', async ({ page }) => {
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
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `TP ${stamp}` }
			})
		).json()) as { id: string };
		await api.post('/api/v1/projects', {
			data: { orgId: client.id, name: `Office move ${stamp}`, startOn: '2026-12-01' }
		});
		const done = (await (
			await api.post('/api/v1/projects', {
				data: { orgId: client.id, name: `Office done ${stamp}`, startOn: '2026-12-01' }
			})
		).json()) as { id: string; version: number };
		await api.patch(`/api/v1/projects/${done.id}`, {
			data: { version: done.version, status: 'completed' }
		});
		const ticket = (await (
			await api.post('/api/v1/tickets', {
				data: { orgId: client.id, title: `Printer after the move ${stamp}` }
			})
		).json()) as { id: string; reference: string };
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto(`/tickets/${ticket.id}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const section = page.locator('[data-section="project"]');
		await expect(section).toContainText('None.');

		// Only the client's projects still under way are offered.
		const finder = section.getByRole('combobox', { name: 'Find a project' });
		const results = section.getByRole('listbox', { name: 'Find a project results' });
		await expect(async () => {
			await finder.fill(stamp);
			await expect(results.getByRole('option', { name: /Office move/ })).toBeVisible({
				timeout: 2000
			});
		}).toPass({ timeout: 15_000 });
		await expect(results.getByRole('option', { name: /Office done/ })).toHaveCount(0);
		await results.getByRole('option', { name: /Office move/ }).click();
		await expect(page.getByText('Project set.')).toBeVisible();
		const link = section.getByRole('link', { name: `Office move ${stamp}` });
		await expect(link).toBeVisible();
		await expect(section).toContainText('Active');

		// The project lists it under Related Tickets.
		await link.click();
		await expect(page.getByRole('heading', { name: `Office move ${stamp}` })).toBeVisible();
		const related = page.getByRole('list', { name: 'Related tickets' });
		await expect(related.getByRole('listitem')).toHaveCount(1);
		await expect(related).toContainText(`${ticket.reference} · Printer after the move ${stamp}`);
		await expect(related).toContainText('Unassigned');
		await related.getByRole('link', { name: new RegExp(ticket.reference) }).click();

		// Removed again: the ticket's activity says so, and the project's list is empty.
		await expect(page).toHaveURL(new RegExp(`/tickets/${ticket.id}`));
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		await section.getByRole('button', { name: `Remove from Office move ${stamp}` }).click();
		await expect(page.getByText('Removed from the project.')).toBeVisible();
		await expect(section).toContainText('None.');
		await expect(page.getByText(`removed it from project Office move ${stamp}`)).toBeVisible();
		await expect(page.getByText(`related it to project Office move ${stamp}`)).toBeVisible();
	});

	test('the tickets list filters by project, shows it, and saves it in a view', async ({
		page
	}) => {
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
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `TL ${stamp}` }
			})
		).json()) as { id: string };
		const project = (await (
			await api.post('/api/v1/projects', {
				data: { orgId: client.id, name: `Rollout ${stamp}`, startOn: '2026-12-01' }
			})
		).json()) as { id: string };
		await api.post('/api/v1/tickets', {
			data: { orgId: client.id, title: `About the rollout ${stamp}`, projectId: project.id }
		});
		await api.post('/api/v1/tickets', {
			data: { orgId: client.id, title: `Something else ${stamp}` }
		});
		await api.dispose();

		await signInPage(page, ownerEmail, ownerPassword);
		await page.goto(`/tickets?view=open&q=${stamp}`);
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const table = page.getByRole('table', { name: 'Tickets' });
		await expect(table.getByRole('row')).toHaveCount(3);
		await expect(table.getByRole('columnheader', { name: 'Project' })).toBeVisible();
		await expect(table.getByRole('link', { name: `Rollout ${stamp}`, exact: true })).toBeVisible();

		// Picking a project narrows the list to its tickets.
		const finder = page.getByRole('combobox', { name: 'Project' });
		const results = page.getByRole('listbox', { name: 'Project results' });
		await expect(async () => {
			await finder.fill(stamp);
			await expect(results.getByRole('option', { name: /Rollout/ })).toBeVisible({
				timeout: 2000
			});
		}).toPass({ timeout: 15_000 });
		await results.getByRole('option', { name: /Rollout/ }).click();
		await expect(page).toHaveURL(new RegExp(`project=${project.id}`));
		await expect(page.getByText(`Showing project Rollout ${stamp} · show all`)).toBeVisible();
		await expect(table.getByRole('row')).toHaveCount(2);
		await expect(table).toContainText(`About the rollout ${stamp}`);

		// Saved as a view, it keeps the project.
		await page.getByRole('button', { name: 'Save View' }).click();
		const dialog = page.getByRole('dialog', { name: 'Save This View' });
		await expect(dialog).toContainText(`Rollout ${stamp}`);
		await dialog.getByLabel('Name').fill(`Rollout view ${stamp}`);
		await dialog.getByRole('button', { name: 'Save' }).click();
		const tab = page.getByRole('link', { name: `Rollout view ${stamp}` });
		await expect(tab).toHaveAttribute('aria-current', 'page');
		await expect(page).toHaveURL(new RegExp(`project=${project.id}`));
		await page.getByRole('button', { name: 'Delete View' }).click();
		await expect(tab).toHaveCount(0);

		// The project's Related Tickets opens the same list.
		await page.goto(`/projects/${project.id}`);
		await page.getByRole('link', { name: 'Open in Tickets' }).click();
		await expect(page).toHaveURL(new RegExp(`project=${project.id}`));
		await expect(page.getByText(`Showing project Rollout ${stamp} · show all`)).toBeVisible();
		await expect(table).toContainText(`About the rollout ${stamp}`);
	});
});
