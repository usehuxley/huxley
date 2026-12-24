import { expect, request, test, type Page } from '@playwright/test';
import { signInApi, signInPage } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';
import { switchOnTriggers } from '#lib/testing/workflows.ts';

// Full-stack: needs the API and the service-desk preset (crm). The contracts
// and sales modules are optional: the test turns them on.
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

test.describe('sales pipeline', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a lead is converted, moved through the pipeline and won', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const company = `Initech ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			const on = await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
			expect(on.status(), await on.text()).toBe(200);
		}
		await api.dispose();

		await signIn(page);
		// Sources are a list kept in Settings.
		const source = `Trade show ${stamp}`;
		await page.goto('/settings/sales');
		const sources = page.getByRole('list', { name: 'Lead and Opportunity Sources' });
		await expect(sources).toContainText('Referral');
		await page.getByLabel('Add to Lead and Opportunity Sources').fill(source);
		await page.getByLabel('Add to Lead and Opportunity Sources').press('Enter');
		await expect(sources).toContainText(source);

		await openFromMenu(page, 'Leads');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Leads');
		await page.getByRole('button', { name: 'New Lead' }).click();
		const add = page.getByRole('dialog', { name: 'New Lead' });
		await add.getByLabel('Company').fill(company);
		await add.getByLabel('First name').fill('Peter');
		await add.getByLabel('Last name').fill('Gibbons');
		await add.getByLabel('Email').fill(`peter-${stamp}@initech.example`);
		await add.getByLabel('Source').selectOption(source);
		await add.getByRole('button', { name: 'Add Lead' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(company);

		// Converting makes the client, the contact and the opportunity.
		await page.getByRole('button', { name: 'Convert' }).click();
		const convert = page.getByRole('dialog', { name: `Convert ${company}` });
		await convert.getByLabel('Name', { exact: true }).fill(`Managed services ${stamp}`);
		await convert.getByLabel('Monthly recurring').fill('2400');
		// Money fields take grouped amounts and show them grouped once left.
		await convert.getByLabel('One-time value').fill('5,000');
		await expect(convert.getByLabel('Monthly recurring')).toHaveValue('2,400');
		await expect(convert.getByLabel('Currency')).toHaveValue('USD');
		await convert.getByRole('button', { name: 'Convert' }).click();
		// Converting goes on to the new opportunity, which can take a moment.
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Managed services ${stamp}`, {
			timeout: 20_000
		});
		await expect(page.getByLabel('Contact')).toHaveText(/Peter Gibbons/);
		await expect(page.getByLabel('Source')).toHaveValue(source);
		const opportunity = page.url();

		// Moving along the stages keeps history.
		const stages = page.getByRole('group', { name: 'Stage' });
		await stages.getByRole('button').nth(1).click();
		await expect(
			page.getByRole('list', { name: 'Stage history' }).getByRole('listitem')
		).toHaveCount(2);

		// Won, with a reason.
		await page.getByRole('button', { name: 'Won', exact: true }).click();
		const won = page.getByRole('dialog', { name: 'Mark it won' });
		await won.getByLabel('Reason').selectOption({ label: 'Relationship' });
		await won.getByLabel('Note').fill('They liked our response times');
		await won.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('They liked our response times')).toBeVisible();
		await expect(page.getByText('100% likely')).toBeVisible();

		// It's on the list of won deals, with its client.
		await openFromMenu(page, 'Pipeline');
		await page.getByRole('button', { name: 'List' }).click();
		await page.getByLabel('Status').selectOption('won');
		const row = page
			.getByRole('table', { name: 'Opportunities' })
			.getByRole('row')
			.filter({ hasText: `Managed services ${stamp}` });
		await expect(row).toContainText(company);
		await expect(row).toContainText('$5,000');

		// Renaming a source renames it where it's used.
		await page.goto('/settings/sales');
		await page.getByRole('button', { name: `Rename ${source}` }).click();
		await page.getByLabel(`New name for ${source}`).fill(`Expo ${stamp}`);
		await page.getByLabel(`New name for ${source}`).press('Enter');
		await expect(sources).toContainText(`Expo ${stamp}`);
		await page.goto(opportunity);
		await expect(page.getByLabel('Source')).toHaveValue(`Expo ${stamp}`);
	});
});

test.describe('quotes', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('a quote is built from the catalog, sent and accepted, which wins the deal', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const product = await api.post('/api/v1/catalog/products', {
			data: {
				orgId: root,
				product: {
					sku: `FG-${stamp}`,
					name: `Firewall ${stamp}`,
					kind: 'product',
					cost: '800',
					price: '1000'
				}
			}
		});
		expect(product.status(), await product.text()).toBe(201);
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Contoso ${stamp}` }
			})
		).json()) as { id: string };
		const opp = (await (
			await api.post('/api/v1/opportunities', {
				data: { orgId: client.id, opportunity: { name: `Firewall refresh ${stamp}` } }
			})
		).json()) as { id: string };
		await api.dispose();

		await signIn(page);
		await page.goto(`/sales/opportunities/${opp.id}`);
		await page.getByRole('link', { name: 'New Quote' }).click();
		await page.getByRole('button', { name: 'Start the Quote' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Firewall refresh ${stamp}`);

		// Lines: one from the catalog, one written in, monthly.
		await page
			.getByLabel('Add from the catalog')
			.selectOption({ label: `Firewall ${stamp} · FG-${stamp} · $1,000` });
		await page.getByLabel('Quantity').first().fill('2');
		await page.getByRole('button', { name: 'Line', exact: true }).click();
		await page.getByLabel('Item name').nth(1).fill('Managed firewall');
		await page.getByLabel('Billing').nth(1).selectOption('monthly');
		await page.getByLabel('Unit price').nth(1).fill('25');
		await page.getByLabel('Unit cost').nth(1).fill('15');
		const totals = page.getByLabel('Totals');
		await expect(totals).toContainText('$2,000');
		await expect(totals).toContainText('$25');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Unsaved changes')).toBeHidden();

		await page.getByRole('button', { name: 'Mark Sent' }).click();
		await expect(page.getByRole('list', { name: 'Revisions' })).toContainText('Revision 1');
		await page.getByRole('button', { name: 'Accepted', exact: true }).click();
		const dialog = page.getByRole('dialog', { name: 'Record the acceptance' });
		await dialog.getByLabel('Accepted by').fill('Rosa Park');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Accepted by Rosa Park')).toBeVisible();

		// The opportunity is won.
		await page
			.getByRole('link', { name: `Firewall refresh ${stamp}` })
			.first()
			.click();
		await expect(page.getByText('100% likely')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Quotes' })).toContainText('Accepted');
	});

	test('a quote that needs review is sent back for changes, with comments', async ({ page }) => {
		// It waits on the review workflow twice; give a busy runner room.
		test.setTimeout(300_000);
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const title = `Review me ${stamp}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<import('@playwright/test').APIResponse>, status = 0) => {
			const r = await res;
			if (status) expect(r.status(), await r.text()).toBe(status);
			else expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const me = (await json<{ id: string }>(api.get('/api/v1/auth/me'))).id;
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Fabrikam ${stamp}` }
			})
		);
		// Rules are instance-wide: this one matches only this test's quote.
		const rule = await json<{ id: string }>(
			api.post('/api/v1/sales/review-rules', {
				data: {
					name: `Review ${stamp}`,
					kind: 'expression',
					expression: `quote.title == '${title}'`,
					reviewers: `user:${me}`
				}
			}),
			201
		);
		// The Quote review pack, at the client.
		const pack = await json<{ uploadId: string; version: string }>(
			api.post(`/api/v1/packs/builtin/huxley/quote-review?orgId=${client.id}`)
		);
		const installed = await json<{ items: { workflows: Record<string, string> } }>(
			api.post(`/api/v1/packs/uploads/${pack.uploadId}/install`, {
				data: { orgId: client.id, version: pack.version }
			})
		);
		for (const id of Object.values(installed.items.workflows)) {
			await switchOnTriggers(api, id);
		}
		const quote = await json<{ id: string }>(
			api.post('/api/v1/quotes', {
				data: {
					orgId: client.id,
					quote: {
						title,
						lines: [{ name: 'Rack server', unitCost: '900', unitPrice: '1000' }]
					}
				}
			}),
			201
		);

		try {
			await signIn(page);
			await page.goto(`/sales/quotes/${quote.id}`);
			await expect(page.getByText('Needs review', { exact: true })).toBeVisible();
			await expect(page.getByRole('list', { name: 'Why it needs review' })).toContainText(
				`Review ${stamp}`
			);
			await expect(page.getByRole('button', { name: 'Mark Sent' })).toBeHidden();

			// A comment on the line, mentioning nobody but noting it.
			await page.getByLabel('On', { exact: true }).selectOption({ label: 'Rack server' });
			await page.getByLabel('Add a comment').fill('Is the margin right?');
			await page.getByRole('button', { name: 'Comment', exact: true }).click();
			const open = page.getByRole('list', { name: 'Open comments' });
			await expect(open).toContainText('On Rack server');
			await expect(open).toContainText('Is the margin right?');
			await expect(page.getByText('1 open comment')).toBeVisible();

			await page.getByRole('button', { name: 'Submit for Review' }).click();
			await expect(page.getByText('In review', { exact: true })).toBeVisible();
			// The workflow asks the reviewer (the owner, here).
			await expect(async () => {
				await page.reload();
				await expect(page.getByText('Your review')).toBeVisible({ timeout: 1000 });
			}).toPass({ timeout: 120_000 });
			await page.getByLabel('Review comment').fill('Price it at 1100');
			await page.getByRole('button', { name: 'Request Changes' }).click();
			await expect(async () => {
				await page.reload();
				await expect(page.getByText('Changes requested', { exact: true }).first()).toBeVisible({
					timeout: 1000
				});
			}).toPass({ timeout: 120_000 });
			await expect(page.getByRole('list', { name: 'Review history' })).toContainText(
				'Price it at 1100'
			);

			// Resolving the thread tidies it away.
			await open.getByRole('button', { name: 'Resolve' }).click();
			await expect(page.getByText('No open comments.')).toBeVisible();
		} finally {
			await api.delete(`/api/v1/sales/review-rules/${rule.id}`);
			await api.dispose();
		}
	});

	test('an accepted quote becomes an order, delivered from stock and handed to an agreement', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<import('@playwright/test').APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales', 'inventory']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const product = await json<{ id: string }>(
			api.post('/api/v1/catalog/products', {
				data: {
					orgId: root,
					product: {
						sku: `NUC-${stamp}`,
						name: `Mini PC ${stamp}`,
						kind: 'product',
						cost: '400',
						price: '600'
					}
				}
			})
		);
		const item = await json<{ id: string }>(
			api.post('/api/v1/inventory/items', {
				data: { orgId: root, item: { productId: product.id } }
			})
		);
		const shelf = await json<{ id: string }>(
			api.post('/api/v1/inventory/locations', {
				data: { orgId: root, location: { name: `Shelf ${stamp}`, kind: 'warehouse' } }
			})
		);
		await json(
			api.post('/api/v1/inventory/movements', {
				data: { kind: 'receive', itemId: item.id, locationId: shelf.id, quantity: 2 }
			})
		);
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: `Hooli ${stamp}` } })
		);
		const quote = await json<{ id: string; version: number }>(
			api.post('/api/v1/quotes', {
				data: {
					orgId: client.id,
					quote: {
						title: `Kiosks ${stamp}`,
						lines: [
							{ productId: product.id, quantity: 2 },
							{ name: 'Managed kiosk', billing: 'monthly', quantity: 2, unitPrice: '30' }
						]
					}
				}
			})
		);
		const sent = await json<{ version: number }>(
			api.post(`/api/v1/quotes/${quote.id}/send`, { data: { version: quote.version } })
		);
		await json(
			api.post(`/api/v1/quotes/${quote.id}/decision`, {
				data: { accept: true, name: 'Gavin Belson', version: sent.version }
			})
		);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Orders');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Orders');
		await page.getByRole('link', { name: `Kiosks ${stamp}` }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Kiosks ${stamp}`);
		const lines = page.getByRole('region', { name: 'Lines' });
		await expect(lines).toContainText('Short');

		await page.getByRole('button', { name: 'Set Aside Stock' }).click();
		await expect(lines).toContainText('Ready');
		await page.getByRole('button', { name: 'Deliver What’s Ready' }).click();
		await expect(lines.getByText('Delivered', { exact: true })).toBeVisible();
		await expect(lines).toContainText('For the agreement');

		await page.getByRole('button', { name: 'Make the Agreement' }).click();
		const agreement = page.getByRole('dialog', { name: 'Make the Agreement' });
		await agreement.getByRole('button', { name: 'Make It' }).click();
		await expect(page.getByText('Fulfilled', { exact: true })).toBeVisible();
		await expect(page.getByText(`Agreement: Kiosks ${stamp}`)).toBeVisible();
		// The dialog's own close button lingers while it animates away.
		await expect(agreement).toBeHidden();
		await page
			.getByRole('button', { name: 'Close', exact: true })
			.filter({ hasText: 'Close' })
			.click();
		await expect(page.getByText('Closed', { exact: true })).toBeVisible();
	});

	test('activities are planned and logged on a deal', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Pied Piper ${stamp}` }
			})
		).json()) as { id: string };
		const opp = (await (
			await api.post('/api/v1/opportunities', {
				data: { orgId: client.id, opportunity: { name: `Compression ${stamp}` } }
			})
		).json()) as { id: string };
		await api.dispose();

		await signIn(page);
		await page.goto(`/sales/opportunities/${opp.id}`);
		await page.getByRole('button', { name: 'Log or Plan Something' }).click();
		await page.getByLabel('What').fill(`Send pricing ${stamp}`);
		await page.getByRole('button', { name: 'Add', exact: true }).click();
		const todo = page.getByRole('list', { name: 'Open tasks' });
		await expect(todo).toContainText(`Send pricing ${stamp}`);

		await page.getByRole('button', { name: 'Log or Plan Something' }).click();
		await page.getByLabel('Kind').selectOption('call');
		await page.getByLabel('What').fill('Intro call');
		await page.getByLabel('Minutes').fill('20');
		await page.getByRole('button', { name: 'Add', exact: true }).click();
		const history = page.getByRole('list', { name: 'Activity history' });
		await expect(history).toContainText('Intro call');
		await expect(history).toContainText('20 min');

		await openFromMenu(page, 'Activities');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('My Activities');
		const item = page.getByRole('listitem').filter({ hasText: `Send pricing ${stamp}` });
		await item.getByRole('button', { name: 'Done' }).click();
		await expect(page.getByRole('list', { name: 'Done Lately' })).toContainText(
			`Send pricing ${stamp}`
		);
	});

	test("a meeting on a deal goes on its owner's calendar and the dispatch board", async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const me = ((await (await api.get('/api/v1/auth/me')).json()) as { id: string }).id;
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Hooli ${stamp}` }
			})
		).json()) as { id: string };
		const opp = (await (
			await api.post('/api/v1/opportunities', {
				data: { orgId: client.id, opportunity: { name: `Nucleus ${stamp}` } }
			})
		).json()) as { id: string };
		// Two days on, 09:00 here; booked on a ticket that day too, so I'm on
		// the dispatch board.
		const day = new Date();
		day.setDate(day.getDate() + 2);
		day.setHours(9, 0, 0, 0);
		const ticket = (await (
			await api.post('/api/v1/tickets', { data: { orgId: root, title: `Prep ${stamp}` } })
		).json()) as { id: string };
		const booked = await api.post(`/api/v1/tickets/${ticket.id}/appointments`, {
			data: {
				userId: me,
				startsAt: day.toISOString(),
				endsAt: new Date(day.getTime() + 1_800_000).toISOString()
			}
		});
		expect(booked.status(), await booked.text()).toBe(201);
		await api.dispose();
		const pad = (n: number) => String(n).padStart(2, '0');
		const ymd = `${day.getFullYear()}-${pad(day.getMonth() + 1)}-${pad(day.getDate())}`;

		await signIn(page);
		await page.goto(`/sales/opportunities/${opp.id}`);
		await page.getByRole('button', { name: 'Log or Plan Something' }).click();
		await page.getByLabel('Kind').selectOption('meeting');
		await page.getByLabel('What').fill(`Demo ${stamp}`);
		await page.getByLabel('Starts').fill(`${ymd}T10:00`);
		await page.getByLabel('Starts').blur();
		// The end follows the start: an hour on.
		await expect(page.getByLabel('Ends')).toHaveValue(`${ymd}T11:00`);
		await page.getByLabel('Where').fill('Their office');
		await page.getByRole('button', { name: 'Add', exact: true }).click();
		const coming = page.getByRole('list', { name: 'Upcoming meetings' });
		await expect(coming).toContainText(`Demo ${stamp}`);
		await expect(coming).toContainText('Their office');

		// Moved to the afternoon.
		await coming.getByRole('button', { name: 'Change' }).click();
		const change = page.getByRole('form', { name: `Change Demo ${stamp}` });
		await change.getByLabel('Starts').fill(`${ymd}T14:00`);
		await change.getByLabel('Ends').fill(`${ymd}T15:30`);
		await change.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('Meeting changed.')).toBeVisible();
		await expect(change).toBeHidden();

		// On the dispatch board, that day, linking back to the deal.
		const monday = new Date(day);
		monday.setDate(monday.getDate() - ((monday.getDay() + 6) % 7));
		await page.goto(
			`/dispatch?week=${monday.getFullYear()}-${pad(monday.getMonth() + 1)}-${pad(monday.getDate())}`
		);
		const row = page
			.getByRole('row')
			.filter({ has: page.getByRole('rowheader', { name: 'E2E User' }) });
		const meeting = row.getByRole('link', { name: new RegExp(`Demo ${stamp}`) });
		await expect(meeting).toContainText(`Nucleus ${stamp}`);
		await meeting.click();
		await expect(page).toHaveURL(new RegExp(`/sales/opportunities/${opp.id}$`));

		// Deleted: off the deal (and the calendar).
		await page
			.getByRole('list', { name: 'Upcoming meetings' })
			.getByRole('button', { name: 'Change' })
			.click();
		await page.getByRole('button', { name: 'Delete Meeting' }).click();
		await expect(page.getByText('Deleted.')).toBeVisible();
		await expect(page.getByRole('list', { name: 'Upcoming meetings' })).toHaveCount(0);
	});

	test('the forecast shows the quarter against quota, and the sales dashboard is there', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const me = ((await (await api.get('/api/v1/auth/me')).json()) as { id: string }).id;
		const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
			id: string;
			parentId: string | null;
		}[];
		const root = orgs.find((o) => o.parentId === null)!.id;
		const client = (await (
			await api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Raviga ${stamp}` }
			})
		).json()) as { id: string };
		const today = new Date().toISOString().slice(0, 10);
		const made = await api.post('/api/v1/opportunities', {
			data: {
				orgId: client.id,
				opportunity: {
					name: `Forecasted ${stamp}`,
					amount: '1234',
					forecast: 'commit',
					ownerId: me,
					closeDate: today
				}
			}
		});
		expect(made.status(), await made.text()).toBe(201);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Forecast');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Forecast');
		const table = page.getByRole('table', { name: 'Forecast by owner' });
		await expect(table).toBeVisible();
		await page.getByRole('button', { name: 'Set a Quota' }).click();
		const quota = page.getByRole('dialog', { name: /^Quota for Q\d/ });
		await quota.getByLabel('First-year value to win').fill('987654');
		await quota.getByRole('button', { name: 'Save' }).click();
		await expect(table).toContainText('$987,654');

		await page.goto('/dashboards/sales');
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Sales');
		await expect(page.getByText('Open pipeline', { exact: true })).toBeVisible();
	});
});

test.describe('sales lists', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'the crm module is off in this run');

	test('leads, quotes and orders are searched and filtered, and keep it in the address', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		const json = async <T>(res: Promise<import('@playwright/test').APIResponse>) => {
			const r = await res;
			expect(r.ok(), await r.text()).toBeTruthy();
			return (await r.json()) as T;
		};
		await signInApi(api, ownerEmail, ownerPassword);
		for (const module of ['contracts', 'sales']) {
			await api.put(`/api/v1/modules/${module}`, { data: { enabled: true } });
		}
		const orgs = await json<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		for (const [name, status] of [
			['Globex', 'new'],
			['Umbrella', 'working']
		]) {
			await json(
				api.post('/api/v1/leads', {
					data: { orgId: root, lead: { companyName: `${name} ${stamp}`, status } }
				})
			);
		}
		const client = await json<{ id: string }>(
			api.post('/api/v1/orgs', {
				data: { parentId: root, kind: 'client', name: `Vandelay ${stamp}` }
			})
		);
		for (const title of ['Latex', 'Chips']) {
			await json(
				api.post('/api/v1/quotes', {
					data: { orgId: client.id, quote: { title: `${title} ${stamp}`, lines: [] } }
				})
			);
		}
		await api.dispose();

		await signIn(page);
		// Leads: typing searches, a filter applies as it's picked, and both
		// survive a reload.
		await page.goto('/sales/leads');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const leads = page.getByRole('table', { name: 'Leads' });
		await page.getByLabel('Search leads').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await expect(leads.getByRole('row')).toHaveCount(3);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Working' }).click();
		await expect(page).toHaveURL(/[?&]status=working/);
		await expect(leads.getByRole('row')).toHaveCount(2);
		await expect(leads).toContainText(`Umbrella ${stamp}`);
		await page.reload();
		await expect(page.getByLabel('Search leads')).toHaveValue(stamp);
		await expect(page.getByRole('button', { name: 'Status: Working' })).toBeVisible();
		await expect(leads).not.toContainText(`Globex ${stamp}`);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/status=/);
		await expect(page.getByLabel('Search leads')).toHaveValue('');

		// Quotes: by words, then by client and status.
		await page.goto('/sales/quotes');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const quotes = page.getByRole('table', { name: 'Quotes' });
		await page.getByLabel('Search quotes').fill(`Latex ${stamp}`);
		await expect(page).toHaveURL(/[?&]q=Latex/);
		await expect(quotes.getByRole('row')).toHaveCount(2);
		await page.getByLabel('Search quotes').fill('');
		await page.getByRole('button', { name: 'Client', exact: true }).click();
		await page
			.getByLabel('Filter by client')
			.getByRole('checkbox', { name: `Vandelay ${stamp}` })
			.click();
		await expect(page).toHaveURL(new RegExp(`[?&]org=${client.id}`));
		await expect(page).not.toHaveURL(/[?&]q=/);
		await expect(quotes.getByRole('row')).toHaveCount(3);
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Sent' }).click();
		await expect(page.getByText('No quotes match')).toBeVisible();

		// Orders: the same search, kept in the address.
		await page.goto(`/sales/orders?q=${stamp}&status=open`);
		await expect(page.getByLabel('Search orders')).toHaveValue(stamp);
		await expect(page.getByRole('button', { name: 'Status: Open' })).toBeVisible();
		await expect(page.getByText('No orders match')).toBeVisible();
	});
});
