import type { Page } from '@playwright/test';

/** Spaces on the rail, and the menu items in each. */
const SPACE_OF: Record<string, string> = {
	'My Work': 'Home',
	'My Time': 'Home',
	Approvals: 'Home',
	Tickets: 'Desk',
	Projects: 'Desk',
	Capacity: 'Desk',
	'Ticket Templates': 'Desk',
	'Project Templates': 'Desk',
	Stories: 'Desk',
	Board: 'Desk',
	Epics: 'Desk',
	Iterations: 'Desk',
	Knowledge: 'Clients',
	Assets: 'Clients',
	Overview: 'Engine',
	Studio: 'Engine',
	Workflows: 'Engine',
	Runs: 'Engine',
	Forms: 'Engine',
	Scripts: 'Engine',
	Snippets: 'Engine',
	Reports: 'Engine',
	'Report Blocks': 'Engine',
	Widgets: 'Engine',
	Integrations: 'Engine',
	Datasets: 'Engine',
	Variables: 'Engine',
	'SQL Console': 'Engine',
	Agents: 'Engine',
	Dashboards: 'Engine',
	'Reports & Dashboards': 'Home',
	Catalog: 'Sales',
	Campaigns: 'Sales',
	Lists: 'Sales',
	Storefront: 'Sales',
	Inventory: 'Business',
	Purchasing: 'Business',
	Vendors: 'Business',
	Billing: 'Business',
	'Payroll Export': 'Business',
	Agreements: 'Business',
	Expenses: 'Business',
	Pipeline: 'Sales',
	Leads: 'Sales',
	Quotes: 'Sales',
	Orders: 'Sales',
	Forecast: 'Sales',
	Activities: 'Sales',
	People: 'Business',
	Skills: 'Business',
	Certifications: 'Business',
	Timesheets: 'Business',
	'Advised Clients': 'Advisory',
	'Advisor Dashboard': 'Advisory',
	'Compliance Overview': 'Advisory',
	'Business Reviews': 'Advisory',
	'Alignment Reviews': 'Advisory',
	Standards: 'Advisory',
	Programs: 'Advisory',
	Risks: 'Advisory',
	'Access Map': 'Advisory',
	Questionnaires: 'Advisory',
	Policies: 'Advisory',
	'Vendor Risk': 'Advisory',
	'Policies to Read': 'Advisory',
	Frameworks: 'Advisory',
	Controls: 'Advisory',
	Development: 'Settings'
};

/** Opens a page the way a person would: its space on the rail, then the space's menu. */
export async function openFromMenu(page: Page, item: string) {
	const space = SPACE_OF[item];
	if (!space) throw new Error(`No space for ${item}`);
	const spaceLink = page
		.getByRole('navigation', { name: 'Spaces' })
		.getByRole('link', { name: space, exact: true });
	const spaceHref = await spaceLink.getAttribute('href');
	await spaceLink.click();
	const link = page
		.getByRole('complementary', { name: `${space} menu` })
		.getByRole('link', { name: item, exact: true });
	const href = await link.getAttribute('href');
	// A space opens on its first page: clicking that again would load it a
	// second time while the test goes on, and that late load can replace
	// what the test's first save brings back.
	if (href !== spaceHref) await link.click();
	// Wait for the page itself: the one before may have similar fields.
	await page.waitForURL((url) => url.pathname === href);
	await page.waitForLoadState();
}
