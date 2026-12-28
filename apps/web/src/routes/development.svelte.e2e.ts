import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import {
	signInApi,
	signInPage,
	goBackHydrated,
	gotoHydrated,
	reloadHydrated
} from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-131): development stories. They turn the development
// module on, so they stay out of the run where every module must stay off.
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

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('development', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a story is created, edited, moved to done and archived', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/development', { data: { enabled: true } }));
		await ok(api.post('/api/v1/dev/labels', { data: { name: `Login ${stamp}`, color: 'violet' } }));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Stories');
		await expect(page.getByRole('heading', { name: 'Stories', level: 1 })).toBeVisible();

		// A new internal story, with a Markdown description and a label.
		await page.getByRole('link', { name: 'New Story' }).click();
		// The list has a Type filter too: wait for the form.
		await expect(page.getByRole('heading', { name: 'New Story', level: 1 })).toBeVisible();
		await page.getByLabel('Type').selectOption('bug');
		await page.getByLabel('Title').fill(`Sign-in loops ${stamp}`);
		await page.getByLabel('Description').fill('Steps:\n\n1. Sign in\n2. **Loop**');
		await page.getByLabel('Estimate').fill('3');
		await page.getByLabel(`Login ${stamp}`).check();
		await page.getByRole('button', { name: 'Create Story' }).click();

		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Sign-in loops ${stamp}`);
		const reference = (await page
			.getByText(/^DEV-\d+$/)
			.first()
			.textContent())!.trim();
		await expect(page.getByRole('document', { name: 'Description' }).locator('strong')).toHaveText(
			'Loop'
		);
		await expect(page.getByText('3 points')).toBeVisible();
		await expect(page.getByText('Internal')).toBeVisible();
		const number = reference.slice(4);
		await expect(page.getByText(new RegExp(`^dev-${number}/sign-in-loops-`))).toBeVisible();

		// Edit it.
		await page.getByRole('button', { name: 'Edit' }).click();
		await page.getByLabel('Title').fill(`Sign-in loops forever ${stamp}`);
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(
			`Sign-in loops forever ${stamp}`
		);

		// Move it to Done from the state picker.
		await page.getByLabel('State').selectOption({ label: 'Done' });
		await expect(page.getByText('Story moved.')).toBeVisible();

		// It's in the list, found by its number.
		await openFromMenu(page, 'Stories');
		await page.getByRole('searchbox', { name: 'Search stories' }).fill(reference);
		await page.getByRole('searchbox', { name: 'Search stories' }).press('Enter');
		const row = page.getByRole('row').filter({ hasText: `Sign-in loops forever ${stamp}` });
		await expect(row).toContainText('Done');
		await expect(row).toContainText(`Login ${stamp}`);

		// Archive it: it leaves the list, and shows under Archived.
		await row.getByRole('link').click();
		await page.getByRole('button', { name: 'Archive' }).click();
		await expect(page.getByText('Story archived.')).toBeVisible();
		await openFromMenu(page, 'Stories');
		await expect(page.getByRole('link', { name: `Sign-in loops forever ${stamp}` })).toHaveCount(0);
		await page.getByLabel('Archived').check();
		await expect(page.getByRole('link', { name: `Sign-in loops forever ${stamp}` })).toBeVisible();
	});
});

test.describe('development planning', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('epics and iterations show progress, and the board moves stories', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/development', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId?: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => !o.parentId)!.id;
		const states = await ok<{ id: string; name: string }[]>(api.get('/api/v1/dev/states'));
		const state = (name: string) => states.find((s) => s.name === name)!.id;
		const today = new Date().toISOString().slice(0, 10);
		const later = new Date(Date.now() + 13 * 86400000).toISOString().slice(0, 10);
		await ok(
			api.post('/api/v1/dev/iterations', {
				data: { name: `Sprint ${stamp}`, startsOn: today, endsOn: later }
			})
		);
		const iterations = await ok<{ id: string; name: string }[]>(api.get('/api/v1/dev/iterations'));
		const sprint = iterations.find((i) => i.name === `Sprint ${stamp}`)!.id;
		const epic = await ok<{ id: string }>(
			api.post('/api/v1/dev/epics', {
				data: { orgId: root, epic: { name: `Checkout ${stamp}` } }
			})
		);
		for (const [title, s, estimate] of [
			[`Cart ${stamp}`, 'Ready', 3],
			[`Pay ${stamp}`, 'Done', 2]
		] as const) {
			await ok(
				api.post('/api/v1/dev/stories', {
					data: {
						orgId: root,
						story: { title, stateId: state(s), estimate, epicId: epic.id, iterationId: sprint }
					}
				})
			);
		}
		await api.dispose();

		await signIn(page);
		// The epic: one of two stories done, 2 of 5 points.
		await openFromMenu(page, 'Epics');
		await page.getByRole('link', { name: `Checkout ${stamp}` }).click();
		// On the epic's own page: the list shows every epic's progress, and
		// a repeated run (or another worker's) has one just like it.
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Checkout ${stamp}`);
		await expect(page.getByText('1 of 2 stories done · 2 of 5 points')).toBeVisible();
		await expect(page.getByRole('link', { name: `Cart ${stamp}` })).toBeVisible();

		// The iteration, current, with the same progress.
		await openFromMenu(page, 'Iterations');
		const it = page.getByRole('listitem').filter({ hasText: `Sprint ${stamp}` });
		await expect(it).toContainText('Current');
		await expect(it).toContainText('1 of 2 stories done');

		// The board for the sprint: drag Cart from Ready to In Progress.
		await it.getByRole('link', { name: `Sprint ${stamp}` }).click();
		await expect(page.getByRole('heading', { name: 'Board', level: 1 })).toBeVisible();
		const column = (name: string) =>
			page.getByRole('region', { name: new RegExp(`^${name}, \\d+$`) });
		await expect(column('Ready').getByRole('link', { name: `Cart ${stamp}` })).toBeVisible();
		const saved = page.waitForResponse((r) => r.url().includes('/move'));
		await column('Ready')
			.getByRole('listitem')
			.filter({ hasText: `Cart ${stamp}` })
			.dragTo(column('In Progress'));
		const response = await saved;
		expect(await response.text()).toContain('"type":"success"');
		await expect(column('In Progress').getByRole('link', { name: `Cart ${stamp}` })).toBeVisible();
		await reloadHydrated(page);
		await expect(column('In Progress').getByRole('link', { name: `Cart ${stamp}` })).toBeVisible();
	});
});

test.describe('working a story', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('tasks, linked stories, files and comments', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/development', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId?: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => !o.parentId)!.id;
		const make = (title: string) =>
			ok<{ id: string; reference: string }>(
				api.post('/api/v1/dev/stories', { data: { orgId: root, story: { title } } })
			);
		const story = await make(`Search ${stamp}`);
		const other = await make(`Index ${stamp}`);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/dev/stories/${story.id}`);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Search ${stamp}`);

		// A checklist.
		const tasks = page.getByRole('region', { name: 'Tasks' });
		await tasks.getByLabel('New task').fill('Write the query');
		await tasks.getByRole('button', { name: 'Add Task' }).click();
		await expect(tasks.getByRole('checkbox', { name: 'Write the query' })).toBeVisible();
		await tasks.getByLabel('New task').fill('Add an index');
		await tasks.getByRole('button', { name: 'Add Task' }).click();
		await tasks.getByRole('checkbox', { name: 'Write the query' }).check();
		await expect(tasks.getByRole('heading')).toContainText('1/2');

		// It's blocked by the other story, by reference.
		const links = page.getByRole('region', { name: 'Linked stories' });
		await links.getByLabel('Relation').selectOption('blocks');
		await links.getByLabel('Story to link').fill(other.reference);
		await links.getByRole('button', { name: 'Link' }).click();
		await expect(links.getByRole('link', { name: new RegExp(`Index ${stamp}`) })).toBeVisible();
		await links.getByRole('link', { name: new RegExp(`Index ${stamp}`) }).click();
		await expect(
			page.getByRole('region', { name: 'Linked stories' }).getByText('Blocked by')
		).toBeVisible();
		// Back on this story (the linked one has a Time section too), and
		// interactive, before filling in its time.
		await goBackHydrated(page);
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Search ${stamp}`);

		// Time, in words.
		const time = page.getByRole('region', { name: 'Time' });
		await time.getByLabel('How long').fill('1h15m');
		await time.getByLabel('Time notes').fill('Query plan');
		await time.getByRole('button', { name: 'Log Time' }).click();
		await expect(time.getByRole('heading')).toContainText('1h 15m');
		await expect(time.getByText('Query plan')).toBeVisible();
		await expect(time.getByLabel('Day')).not.toHaveValue('');

		// A file.
		const files = page.getByRole('region', { name: 'Files' });
		await files.getByLabel('File').setInputFiles({
			name: 'notes.txt',
			mimeType: 'text/plain',
			buffer: Buffer.from('query plan')
		});
		await files.getByRole('button', { name: 'Upload' }).click();
		await expect(files.getByText('notes.txt')).toBeVisible();

		// A comment in Markdown, and a reply.
		const comments = page.getByRole('region', { name: 'Comments' });
		await comments.getByLabel('New comment').fill('Use **trigram** search');
		await comments.getByRole('button', { name: 'Comment', exact: true }).click();
		await expect(comments.locator('strong')).toHaveText('trigram');
		await comments.getByRole('button', { name: 'Reply' }).click();
		await comments.getByLabel('New comment').fill('Agreed');
		await comments.getByRole('button', { name: 'Comment', exact: true }).click();
		await expect(comments.getByText('Agreed')).toBeVisible();
	});
});

test.describe('git linking', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a Git source links a merged pull request and finishes the story', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/development', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId?: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => !o.parentId)!.id;
		const story = await ok<{ id: string; number: number }>(
			api.post('/api/v1/dev/stories', { data: { orgId: root, story: { title: `SSO ${stamp}` } } })
		);

		// Add a GitHub source: its URL and (once) its secret.
		await signIn(page);
		await openFromMenu(page, 'Development');
		await expect(page).toHaveURL(/\/settings\/development$/);
		await page.getByLabel("New source's name").fill(`GitHub ${stamp}`);
		await page.getByRole('button', { name: 'Add Source' }).click();
		const source = page
			.getByRole('listitem')
			.filter({ has: page.getByRole('textbox', { name: `Name of GitHub ${stamp}` }) });
		const url = (await source.locator('code').first().textContent())!.trim();
		const secret = (await source.getByRole('status').locator('code').textContent())!.trim();
		const token = url.split('/hooks/dev/')[1];

		// GitHub delivers a merged pull request that mentions the story.
		const body = JSON.stringify({
			action: 'closed',
			pull_request: {
				number: 12,
				title: `Single sign-on (DEV-${story.number})`,
				body: '',
				html_url: 'https://github.com/acme/app/pull/12',
				state: 'closed',
				merged: true,
				head: { ref: 'sso' },
				user: { login: 'ada' }
			},
			repository: { full_name: 'acme/app' }
		});
		const { createHmac } = await import('node:crypto');
		const signature = `sha256=${createHmac('sha256', secret).update(body).digest('hex')}`;
		const hook = await request.newContext({ baseURL: apiUrl });
		const delivered = await hook.post(`/hooks/dev/${token}`, {
			headers: {
				'content-type': 'application/json',
				'x-github-event': 'pull_request',
				'x-hub-signature-256': signature
			},
			data: body
		});
		expect(delivered.ok(), await delivered.text()).toBeTruthy();
		await hook.dispose();
		await api.dispose();

		await gotoHydrated(page, `/dev/stories/${story.id}`);
		const git = page.getByRole('region', { name: 'Git' });
		await expect(git.getByRole('link', { name: /#12 Single sign-on/ })).toBeVisible();
		await expect(git.getByText('Merged')).toBeVisible();
		// The Development Git pack's workflow (installed with the module)
		// moves it to done, a moment later.
		await expect(async () => {
			await reloadHydrated(page);
			await expect(page.getByLabel('State')).toHaveValue(
				(await page
					.getByLabel('State')
					.locator('option', { hasText: 'Done' })
					.getAttribute('value')) ?? '',
				{ timeout: 2000 }
			);
		}).toPass({ timeout: 30_000 });
	});
});
