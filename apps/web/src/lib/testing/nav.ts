import type { Page } from '@playwright/test';

/** Spaces on the rail, and the menu items in each. */
const SPACE_OF: Record<string, string> = {
	'My work': 'Home',
	'My time': 'Home',
	Approvals: 'Home',
	Tickets: 'Desk',
	Projects: 'Desk',
	Capacity: 'Desk',
	'Ticket templates': 'Desk',
	'Project templates': 'Desk',
	Knowledge: 'Clients',
	Workflows: 'Engine',
	Runs: 'Engine',
	Forms: 'Engine',
	Scripts: 'Engine',
	Snippets: 'Engine',
	Integrations: 'Engine',
	Datasets: 'Engine',
	Variables: 'Engine',
	Dashboards: 'Business',
	Catalog: 'Sales',
	Inventory: 'Business',
	Purchasing: 'Business',
	Billing: 'Business',
	Expenses: 'Business',
	Pipeline: 'Sales',
	Leads: 'Sales',
	Quotes: 'Sales',
	Orders: 'Sales',
	Forecast: 'Sales',
	Activities: 'Sales',
	People: 'Business',
	Timesheets: 'Business',
	'Advised clients': 'Advisory',
	'Advisor dashboard': 'Advisory',
	'Compliance overview': 'Advisory',
	'Business reviews': 'Advisory',
	'Alignment reviews': 'Advisory',
	Standards: 'Advisory',
	Programs: 'Advisory',
	Risks: 'Advisory',
	Questionnaires: 'Advisory',
	Policies: 'Advisory',
	'Vendor risk': 'Advisory',
	'Policies to read': 'Advisory',
	Frameworks: 'Advisory',
	Controls: 'Advisory'
};

/** Opens a page the way a person would: its space on the rail, then the space's menu. */
export async function openFromMenu(page: Page, item: string) {
	const space = SPACE_OF[item];
	if (!space) throw new Error(`No space for ${item}`);
	await page
		.getByRole('navigation', { name: 'Spaces' })
		.getByRole('link', { name: space, exact: true })
		.click();
	const link = page
		.getByRole('complementary', { name: `${space} menu` })
		.getByRole('link', { name: item, exact: true });
	const href = await link.getAttribute('href');
	await link.click();
	// Wait for the page itself: the one before may have similar fields.
	await page.waitForURL((url) => url.pathname === href);
	await page.waitForLoadState();
}
