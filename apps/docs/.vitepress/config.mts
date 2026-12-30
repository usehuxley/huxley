import { defineConfig } from 'vitepress';

const REPO = 'https://github.com/usehuxley/huxley';

/** Links to files outside the site (or to internal documents) go to GitHub. */
function repoLink(href: string): string | null {
	if (/^[a-z]+:|^#|^\//i.test(href)) return null;
	const [path, hash = ''] = href.split('#');
	const internal = /^(\.\/)?(adr\/|DESIGN_DOCUMENT|IMPLEMENTATION_PLAN|api-conventions|performance)/.test(path);
	// The schema is published with the site.
	if (/^(\.\.\/)+schemas\//.test(path)) return path.replace(/^(\.\.\/)+/, '/');
	if (path.startsWith('../')) {
		return `${REPO}/blob/main/${path.replace(/^(\.\.\/)+/, '')}${hash ? `#${hash}` : ''}`;
	}
	if (internal) {
		return `${REPO}/blob/main/docs/${path.replace(/^\.\//, '')}${hash ? `#${hash}` : ''}`;
	}
	return null;
}

export default defineConfig({
	title: 'Huxley',
	description: 'Documentation for Huxley, the automation platform for MSPs.',
	// Pages are copied from the repository's docs/ (scripts/sync-pages.mjs).
	srcDir: 'src',
	cleanUrls: true,
	lastUpdated: false,
	head: [['meta', { name: 'theme-color', content: '#4f46e5' }]],
	markdown: {
		config(md) {
			// The docs are full of {{ expressions }}: in text and inline code
			// they're shown, not read as Vue (code blocks already are).
			const shown = (html: string) => html.replaceAll('{{', '&#123;&#123;').replaceAll('}}', '&#125;&#125;');
			for (const rule of ['text', 'code_inline'] as const) {
				const original = md.renderer.rules[rule]!;
				md.renderer.rules[rule] = (tokens, idx, options, env, self) =>
					shown(original(tokens, idx, options, env, self));
			}
			const render =
				md.renderer.rules.link_open ?? ((tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options));
			md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
				const href = tokens[idx].attrGet('href');
				const outside = href ? repoLink(href) : null;
				if (outside) tokens[idx].attrSet('href', outside);
				return render(tokens, idx, options, env, self);
			};
		}
	},
	themeConfig: {
		nav: [
			{ text: 'Using Huxley', link: '/basics' },
			{ text: 'Automation', link: '/workflows' },
			{ text: 'Administration', link: '/accounts' },
			{ text: 'Running Huxley', link: '/installation' },
			{ text: 'API', link: '/api' }
		],
		// Grouped by who reads them: everyone, then the people using each
		// part of Huxley, then the people setting it up and running it.
		sidebar: [
			{
				text: 'Start here',
				items: [
					{ text: 'Introduction', link: '/' },
					{ text: 'Huxley basics', link: '/basics' },
					{ text: 'Search and shortcuts', link: '/search' },
					{ text: 'Links', link: '/links' }
				]
			},
			{
				text: 'Service desk and clients',
				items: [
					{ text: 'Service desk', link: '/servicedesk' },
					{ text: 'Clients and contacts', link: '/crm' },
					{ text: 'Assets', link: '/assets' },
					{ text: 'Network discovery', link: '/discovery' },
					{ text: 'Knowledge base', link: '/knowledge' },
					{ text: 'Credential vault', link: '/vault' },
					{ text: 'Secret links', link: '/secret-links' },
					{ text: 'Projects', link: '/projects' },
					{ text: 'Changes and problems', link: '/changes' },
					{ text: 'Satisfaction and NPS', link: '/csat' },
					{ text: 'Client health', link: '/health' },
					{ text: 'Client portal', link: '/portal' },
					{ text: 'Development', link: '/development' }
				]
			},
			{
				text: 'Business',
				items: [
					{ text: 'Sales and quoting', link: '/sales' },
					{ text: 'Marketing', link: '/marketing' },
					{ text: 'Product catalog', link: '/catalog' },
					{ text: 'Inventory', link: '/inventory' },
					{ text: 'Purchasing', link: '/purchasing' },
					{ text: 'Vendors', link: '/vendors' },
					{ text: 'Agreements', link: '/agreements' },
					{ text: 'Document signing', link: '/signing' },
					{ text: 'Invoicing', link: '/billing' },
					{ text: 'Expenses', link: '/expenses' },
					{ text: 'Workforce', link: '/workforce' },
					{ text: 'Advisory', link: '/advisory' },
					{ text: 'Compliance', link: '/compliance' },
					{ text: 'Reports', link: '/reports' },
					{ text: 'Dashboards and reporting data', link: '/analytics' },
					{ text: 'QuickBooks Online', link: '/quickbooks' },
					{ text: 'Xero', link: '/xero' }
				]
			},
			{
				text: 'Automation',
				items: [
					{ text: 'Your first workflow', link: '/getting-started' },
					{ text: 'Workflows', link: '/workflows' },
					{ text: 'Expressions', link: '/expressions' },
					{ text: 'Forms', link: '/forms' },
					{ text: 'Scripts and runners', link: '/runners' },
					{ text: 'Datasets', link: '/datasets' },
					{ text: 'Snippets', link: '/snippets' },
					{ text: 'Folders and tags', link: '/folders' },
					{ text: 'Engine projects', link: '/engine-projects' },
					{ text: 'Integrations', link: '/integrations' },
					{ text: 'Git sync', link: '/git-sync' },
					{ text: 'TypeScript SDK', link: '/sdk' },
					{ text: 'Packs', link: '/packs' },
					{ text: 'Writing packs', link: '/pack-authoring' },
					{ text: 'ConnectWise Automate', link: '/cwautomate' },
					{ text: 'ConnectWise Manage', link: '/cwmanage' },
					{ text: 'ImmyBot', link: '/immybot' }
				]
			},
			{
				text: 'AI',
				items: [
					{ text: 'AI providers and steps', link: '/ai' },
					{ text: 'The assistant', link: '/assistant' },
					{ text: 'MCP server', link: '/mcp' }
				]
			},
			{
				text: 'Administration',
				items: [
					{ text: 'Users and access', link: '/accounts' },
					{ text: 'Security', link: '/security' },
					{ text: 'Provisioning (SCIM)', link: '/scim' },
					{ text: 'Themes and branding', link: '/theming' },
					{ text: 'Huxley Agent', link: '/agents' },
					{ text: 'Malware scanning', link: '/attachment-scanning' }
				]
			},
			{
				text: 'Running Huxley',
				items: [
					{ text: 'Installing', link: '/installation' },
					{ text: 'Configuration', link: '/configuration' },
					{ text: 'Operations', link: '/operations' },
					{ text: 'Backup and restore', link: '/backup' },
					{ text: 'Kubernetes', link: '/kubernetes' },
					{ text: 'Plain host (systemd)', link: '/systemd' },
					{ text: 'Cloud templates', link: '/cloud' },
					{ text: 'Observability', link: '/observability' },
					{ text: 'Performance and sizing', link: `${REPO}/blob/main/docs/performance.md` },
					{ text: 'Agent threat model', link: '/agent-threat-model' }
				]
			},
			{
				text: 'Reference',
				items: [
					{ text: 'API', link: '/api' },
					{ text: 'API conventions', link: `${REPO}/blob/main/docs/api-conventions.md` },
					{ text: 'API reference (all endpoints)', link: '/api/reference/', target: '_blank' },
					{ text: 'OpenAPI document', link: '/api/v1/openapi.json', target: '_blank' },
					{ text: 'HWF schema', link: '/schemas/hwf/v1.json', target: '_blank' }
				]
			}
		],
		search: { provider: 'local' },
		socialLinks: [{ icon: 'github', link: REPO }],
		editLink: { pattern: `${REPO}/edit/main/docs/:path`, text: 'Edit this page' },
		footer: { message: 'Released under the MIT License.' }
	}
});
