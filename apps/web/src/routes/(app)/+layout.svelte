<script lang="ts">
	// Editors fill the page under the top bar, edge to edge.
	const FLUSH_ROUTES = [
		'/(app)/runs',
		'/(app)/workflows/[id]',
		'/(app)/forms/[id]/edit',
		'/(app)/scripts/[id]',
		'/(app)/snippets/[id]',
		'/(app)/reports/[id]',
		'/(app)/report-blocks/[id]',
		'/(app)/widgets/[id]',
		'/(app)/dashboards/[id]/edit',
		'/(app)/widget-layouts/[place]',
		'/(app)/tickets/[id]',
		'/(app)/engine/studio/[id]'
	];
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { onMount } from 'svelte';
	import {
		Bell,
		Briefcase,
		Building2,
		CircleUserRound,
		House,
		Inbox,
		Keyboard,
		Settings,
		ShieldCheck,
		TrendingUp,
		Workflow
	} from '@lucide/svelte';
	import {
		CommandPalette,
		UserMenu,
		Workbench,
		type Command,
		type Space,
		type SpaceMenuItem,
		toast,
		tray
	} from '@usehuxley/ui';
	import { hasUnsaved, writeUnsaved } from '#lib/library/unsaved.svelte.ts';
	import { settingsMenu } from '#lib/permissions.ts';
	import type { LayoutProps } from './$types';

	let { children, data }: LayoutProps = $props();

	let can = (p: string) => data.user.grantedPermissions.includes(p);
	let on = (m: string) => data.user.activeModules.includes(m);
	let settings = $derived(settingsMenu(data.user.grantedPermissions, data.user.activeModules));
	let canSeeSettings = $derived(settings.length > 0);

	function item(show: boolean, href: string, label: string, paths?: string[]): SpaceMenuItem[] {
		return show ? [{ href, label, ...(paths ? { paths } : {}) }] : [];
	}

	// Seven spaces, each with its own menu (in labelled groups where it's long). Modules arrive phase by phase
	// (docs/IMPLEMENTATION_PLAN.md) and appear only when on and permitted.
	let spaces: Space[] = $derived.by(() => {
		const desk = on('servicedesk') && can('ticket:read');
		const all: Space[] = [
			{
				id: 'home',
				label: 'Home',
				icon: House,
				href: '/',
				paths: [
					'/',
					'/my-work',
					'/time',
					'/links',
					'/approvals',
					'/notifications',
					'/assistant',
					'/profile',
					'/analytics',
					'/dashboards'
				],
				menu: [
					{
						items: [
							{ href: '/', label: 'Home' },
							...item(desk, '/my-work', 'My Work'),
							...item(desk, '/time', 'My Time'),
							...item(can('link:read') || can('link:manage'), '/links', 'Links'),
							...item(
								can('dashboard:read') || can('report:read'),
								'/analytics',
								'Reports & Dashboards',
								['/dashboards']
							),
							{ href: '/approvals', label: 'Approvals' },
							{ href: '/notifications', label: 'Notifications' },
							...item(can('ai:use'), '/assistant', 'Assistant')
						]
					}
				]
			},
			{
				id: 'clients',
				label: 'Clients',
				icon: Building2,
				href: '/clients',
				paths: ['/clients', '/providers', '/contacts', '/assets', '/knowledge'],
				menu: [
					{
						items: [
							...item(on('crm') && can('crm:read'), '/clients', 'Clients'),
							...item(on('crm') && can('crm:read'), '/providers', 'Providers'),
							...item(on('cmdb') && can('asset:read'), '/assets', 'Assets'),
							...item(on('cmdb') && can('discovery:read'), '/assets/discovery', 'Discovery'),
							...item(on('knowledge') && can('kb:read'), '/knowledge', 'Knowledge')
						]
					}
				]
			},
			{
				id: 'desk',
				label: 'Desk',
				icon: Inbox,
				href: '/tickets',
				paths: ['/tickets', '/dispatch', '/changes', '/projects', '/dev', '/secret-links'],
				menu: [
					{
						label: 'Service desk',
						items: [
							...item(desk, '/tickets', 'Tickets'),
							...item(desk, '/dispatch', 'Dispatch'),
							...item(on('change') && can('ticket:read'), '/changes', 'Changes'),
							...item(
								on('secret_links') && (can('secret_link:create') || can('secret_link:manage')),
								'/secret-links',
								'Secret Links'
							),
							...item(
								on('servicedesk') && can('servicedesk:configure'),
								'/tickets/templates',
								'Ticket Templates'
							)
						]
					},
					{
						label: 'Projects',
						items: [
							...item(on('projects') && can('project:read'), '/projects', 'Projects'),
							...item(on('projects') && can('project:read'), '/projects/capacity', 'Capacity'),
							...item(
								on('projects') && can('project:manage'),
								'/projects/templates',
								'Project Templates'
							)
						]
					},
					{
						label: 'Development',
						items: [
							...item(on('development') && can('dev:read'), '/dev/stories', 'Stories'),
							...item(on('development') && can('dev:read'), '/dev/board', 'Board'),
							...item(on('development') && can('dev:read'), '/dev/epics', 'Epics'),
							...item(on('development') && can('dev:read'), '/dev/iterations', 'Iterations')
						]
					}
				]
			},
			{
				id: 'sales',
				label: 'Sales',
				icon: TrendingUp,
				href: '/sales',
				paths: ['/sales', '/catalog', '/marketing'],
				menu: [
					{
						items: [
							...item(on('sales') && can('sales:read'), '/sales', 'Pipeline'),
							...item(on('sales') && can('sales:read'), '/sales/forecast', 'Forecast'),
							...item(on('sales') && can('sales:read'), '/sales/leads', 'Leads'),
							...item(on('sales') && can('sales:read'), '/sales/quotes', 'Quotes'),
							...item(on('sales') && can('sales:read'), '/sales/orders', 'Orders'),
							...item(on('sales') && can('sales:read'), '/sales/activities', 'Activities'),
							...item(
								on('storefront') && (can('sales:read') || can('sales:configure')),
								'/sales/storefront',
								'Storefront'
							),
							...item(on('sales') && can('sales:read'), '/sales/price-books', 'Price Books'),
							...item(on('contracts') && can('catalog:read'), '/catalog', 'Catalog')
						]
					},
					{
						label: 'Marketing',
						items: [
							...item(
								on('marketing') && can('marketing:read'),
								'/marketing/campaigns',
								'Campaigns'
							),
							...item(on('marketing') && can('marketing:read'), '/marketing/lists', 'Lists'),
							...item(on('marketing') && can('marketing:read'), '/marketing/forms', 'Sign-Up Forms')
						]
					}
				]
			},
			{
				id: 'advisory',
				label: 'Advisory',
				icon: ShieldCheck,
				href: '/advisory',
				paths: ['/advisory', '/compliance', '/vendors/risk'],
				menu: [
					{
						label: 'Advisory',
						items: [
							...item(on('advisory') && can('advisory:read'), '/advisory', 'Advisor Dashboard'),
							...item(
								on('advisory') && can('advisory:read'),
								'/advisory/clients',
								'Advised Clients'
							),
							...item(
								on('advisory') && can('advisory:read'),
								'/advisory/business-reviews',
								'Business Reviews'
							),
							...item(
								on('advisory') && can('advisory:read'),
								'/advisory/alignment-reviews',
								'Alignment Reviews'
							),
							...item(
								on('advisory') && (can('advisory:read') || can('advisory:manage')),
								'/advisory/standards',
								'Standards'
							)
						]
					},
					{
						label: 'Compliance',
						items: [
							...item(on('grc') && can('grc:read'), '/compliance', 'Compliance Overview'),
							...item(on('grc') && can('grc:read'), '/compliance/programs', 'Programs'),
							...item(on('grc') && can('grc:read'), '/compliance/risks', 'Risks'),
							...item(on('grc') && can('grc:read'), '/compliance/access-map', 'Access Map'),
							...item(on('grc') && can('grc:read'), '/compliance/questionnaires', 'Questionnaires'),
							...item(on('grc') && can('grc:read'), '/compliance/policies', 'Policies'),
							...item(
								on('grc') && can('grc:read') && can('vendor:read'),
								'/vendors/risk',
								'Vendor Risk'
							),
							...item(on('grc'), '/compliance/my-policies', 'Policies to Read'),
							...item(
								on('grc') && (can('grc:read') || can('grc:manage')),
								'/compliance/frameworks',
								'Frameworks'
							),
							...item(
								on('grc') && (can('grc:read') || can('grc:manage')),
								'/compliance/controls',
								'Controls'
							)
						]
					}
				]
			},
			{
				id: 'business',
				label: 'Business',
				icon: Briefcase,
				href: '/billing',
				paths: [
					'/agreements',
					'/vendors',
					'/inventory',
					'/purchasing',
					'/billing',
					'/expenses',
					'/signing',
					'/people',
					'/timesheets'
				],
				menu: [
					{
						label: 'Finance',
						items: [
							...item(on('billing') && can('billing:read'), '/billing', 'Billing'),
							...item(
								on('workforce') && can('workforce:manage'),
								'/billing/payroll',
								'Payroll Export'
							),
							...item(on('contracts') && can('agreement:read'), '/agreements', 'Agreements'),
							...item(
								on('expenses') && (can('expense:write') || can('expense:read')),
								'/expenses',
								'Expenses'
							)
						]
					},
					{
						label: 'Documents',
						items: [
							...item(on('signing') && can('sign:read'), '/signing', 'Signing'),
							...item(on('signing') && can('sign:read'), '/signing/templates', 'Signing Templates'),
							...item(on('signing'), '/signing/mine', 'My Signatures')
						]
					},
					{
						label: 'Supply',
						items: [
							...item((on('inventory') || on('grc')) && can('vendor:read'), '/vendors', 'Vendors'),
							...item(on('inventory') && can('procurement:read'), '/purchasing', 'Purchasing'),
							...item(on('inventory') && can('inventory:read'), '/inventory', 'Inventory')
						]
					},
					{
						label: 'Team',
						items: [
							...item(on('workforce') && can('workforce:read'), '/people', 'People'),
							...item(on('workforce') && can('workforce:manage'), '/people/skills', 'Skills'),
							...item(
								on('workforce') && can('workforce:manage'),
								'/people/certifications',
								'Certifications'
							),
							...item(
								on('workforce') && (can('timesheet:approve') || can('workforce:manage')),
								'/timesheets',
								'Timesheets'
							)
						]
					}
				]
			},
			{
				id: 'engine',
				label: 'Engine',
				icon: Workflow,
				href: '/workflows',
				paths: [
					'/engine',
					'/engine/studio',
					'/workflows',
					'/runs',
					'/forms',
					'/scripts',
					'/snippets',
					'/reports',
					'/report-blocks',
					'/widgets',
					'/integrations',
					'/datasets',
					'/variables',
					'/vault',
					'/endpoints'
				],
				menu: [
					{
						items: [...item(can('workflow:read'), '/engine', 'Overview')]
					},
					{
						label: 'Build',
						items: [
							...item(can('engine_project:read'), '/engine/studio', 'Studio'),
							...item(can('workflow:read'), '/workflows', 'Workflows'),
							...item(can('form:submit') || can('form:manage'), '/forms', 'Forms'),
							...item(can('script:read'), '/scripts', 'Scripts'),
							...item(can('snippet:read'), '/snippets', 'Snippets'),
							...item(can('report:read'), '/reports', 'Reports'),
							...item(can('report:read'), '/report-blocks', 'Report Blocks'),
							...item(can('dashboard:read'), '/engine/dashboards', 'Dashboards'),
							...item(can('dashboard:read'), '/widgets', 'Widgets'),
							...item(can('dataset:read'), '/datasets', 'Datasets'),
							...item(can('workflow:read'), '/variables', 'Variables')
						]
					},
					{
						label: 'Examine',
						items: [
							...item(can('workflow:read'), '/runs', 'Runs'),
							...item(can('platform:datasets:sql'), '/datasets/sql', 'SQL Console')
						]
					},
					{
						label: 'Connect',
						items: [
							...item(can('integration:read'), '/integrations', 'Integrations'),
							...item(can('agent:read'), '/endpoints', 'Endpoints')
						]
					}
				]
			},
			{
				// Its button is the gear at the bottom of the rail (railEnd).
				id: 'settings',
				label: 'Settings',
				icon: Settings,
				href: '/settings',
				paths: ['/settings'],
				railButton: false,
				menu: settings
			}
		];
		// A space with nothing in it is left off; the rest open on their first page.
		const first = (s: Space) => s.menu?.flatMap((g) => g.items)[0];
		return all
			.filter((s) => s.id === 'home' || first(s))
			.map((s) => ({ ...s, href: first(s)?.href ?? s.href }));
	});

	const commands: Command[] = [
		{ id: 'home', label: 'Go to Home', group: 'Navigate', run: () => goto(resolve('/(app)')) },
		{
			id: 'settings',
			label: 'Settings: organizations, users, audit log',
			keywords: ['admin', 'roles', 'permissions', 'organizations', 'users', 'audit'],
			group: 'Navigate',
			run: () => goto(resolve('/(app)/settings'))
		},
		{
			id: 'workflows',
			label: 'Go to Workflows',
			keywords: ['automation', 'runs'],
			group: 'Navigate',
			run: () => goto(resolve('/(app)/workflows'))
		},
		{
			id: 'integrations',
			label: 'Go to Integrations',
			keywords: ['openapi', 'api', 'connectors'],
			group: 'Navigate',
			run: () => goto(resolve('/(app)/integrations'))
		},
		{
			id: 'profile',
			label: 'Your profile and sessions',
			keywords: ['password', 'account', 'sessions'],
			group: 'Navigate',
			run: () => goto(resolve('/(app)/profile'))
		}
	];

	let paletteOpen = $state(false);
	let shortcutsOpen = $state(false);
	let paletteQuery = $state('');
	let found: Command[] = $state([]);
	let searching = $state(false);

	type Hit = { kind: string; id: string; title: string; subtitle: string };
	const KIND_LABELS: Record<string, string> = {
		ticket: 'Ticket',
		story: 'Story',
		client: 'Client',
		contact: 'Contact',
		workflow: 'Workflow',
		person: 'Person'
	};

	/** Where a search hit opens. */
	function hitPath(hit: Hit): string {
		switch (hit.kind) {
			case 'ticket':
				return resolve('/(app)/tickets/[id]', { id: hit.id });
			case 'story':
				return resolve('/(app)/dev/stories/[id]', { id: hit.id });
			case 'client':
				return resolve('/(app)/clients/[id]', { id: hit.id });
			case 'contact':
				return resolve('/(app)/contacts/[id]', { id: hit.id });
			case 'workflow':
				return resolve('/(app)/workflows/[id]', { id: hit.id });
			default:
				return data.user.activeModules.includes('workforce') &&
					data.user.grantedPermissions.includes('workforce:read')
					? resolve('/(app)/people/[id]', { id: hit.id })
					: resolve('/(app)/settings/users/[id]', { id: hit.id });
		}
	}

	// Searches as you type, a moment after you stop.
	$effect(() => {
		const q = paletteQuery.trim();
		if (q.length < 2) {
			found = [];
			searching = false;
			return;
		}
		searching = true;
		const controller = new AbortController();
		const timer = setTimeout(() => {
			fetch(`/search?q=${encodeURIComponent(q)}`, { signal: controller.signal })
				.then((res) => (res.ok ? (res.json() as Promise<Hit[]>) : []))
				.then((hits) => {
					found = hits.map((hit) => ({
						id: `${hit.kind}:${hit.id}`,
						label: hit.title,
						detail: hit.subtitle,
						group: KIND_LABELS[hit.kind] ?? hit.kind,
						// eslint-disable-next-line svelte/no-navigation-without-resolve -- hitPath resolves
						run: () => void goto(hitPath(hit))
					}));
					searching = false;
				})
				.catch(() => {
					searching = false;
				});
		}, 200);
		return () => {
			clearTimeout(timer);
			controller.abort();
		};
	});

	// Live unread count: the server pushes it over Server-Sent Events.
	let liveUnread = $state<number | null>(null);
	let unread = $derived(liveUnread ?? data.unreadNotifications);
	onMount(() => {
		const source = new EventSource('/notifications/stream');
		source.addEventListener('unread', (e) => {
			liveUnread = Number((e as MessageEvent<string>).data) || 0;
		});
		return () => source.close();
	});

	// Unsaved editor edits live for this browser tab only (sessionStorage):
	// tabs marked from an earlier visit have nothing kept any more.
	onMount(() => {
		tray.restore();
		for (const item of tray.items) {
			if (item.unsaved && !hasUnsaved(item.key)) tray.update(item.key, { unsaved: false });
		}
	});
	// Back from impersonating someone whose impersonation ran out.
	onMount(() => {
		if (page.url.searchParams.get('impersonation') === 'ended') {
			toast.push({
				title: 'The impersonation ended',
				description: 'You’re back in your own session.'
			});
		}
	});
	// Closing or reloading the browser tab with unsaved edits asks first.
	function beforeUnload(event: BeforeUnloadEvent) {
		if (tray.items.some((i) => i.unsaved)) event.preventDefault();
	}
	function discard(keys: string[]) {
		for (const key of keys) writeUnsaved(key, 0, undefined);
	}
</script>

<svelte:window onbeforeunload={beforeUnload} />

{#snippet bell(onRail: boolean)}
	<a
		href={resolve('/(app)/notifications')}
		class="relative grid size-10 place-items-center rounded-lg {onRail
			? 'text-rail-fg hover:bg-rail-raised hover:text-rail-fg-active'
			: 'text-fg-muted hover:bg-surface-sunken hover:text-fg'} {page.url.pathname.startsWith(
			'/notifications'
		) && onRail
			? 'bg-rail-raised text-rail-fg-active'
			: ''}"
		aria-label={unread > 0 ? `Notifications, ${unread} unread` : 'Notifications'}
	>
		<Bell size={19} />
		{#if unread > 0}
			<span
				class="absolute top-1 right-1 min-w-4 rounded-full bg-danger px-1 text-center text-[10px] leading-4 font-semibold text-danger-fg"
				data-testid={onRail ? 'unread-count' : 'unread-count-top'}
			>
				{unread > 99 ? '99+' : unread}
			</span>
		{/if}
	</a>
{/snippet}
{#snippet account(side: 'right' | 'bottom')}
	<UserMenu name={data.user.displayName} email={data.user.email} {side}>
		{#snippet items(close: () => void)}
			<a
				href={resolve('/(app)/profile')}
				onclick={close}
				class="flex items-center gap-2 rounded-control px-2.5 py-2 font-medium text-fg hover:bg-surface-sunken"
			>
				<CircleUserRound size={15} /> Profile and Security
			</a>
			<button
				type="button"
				onclick={() => {
					close();
					shortcutsOpen = true;
				}}
				class="flex w-full items-center gap-2 rounded-control px-2.5 py-2 text-left font-medium text-fg hover:bg-surface-sunken"
			>
				<Keyboard size={15} /> Keyboard Shortcuts
			</button>
		{/snippet}
	</UserMenu>
{/snippet}

<Workbench
	brand="Huxley"
	{spaces}
	currentPath={page.url.pathname}
	currentSearch={page.url.search}
	onSearch={() => (paletteOpen = true)}
	// eslint-disable-next-line svelte/no-navigation-without-resolve -- tabs hold paths the pages resolved
	onNavigate={(href: string) => goto(href)}
	onDiscard={discard}
	flush={FLUSH_ROUTES.includes(page.route.id ?? '')}
	menuKey="hx-menu-hidden:{data.user.id}"
	bind:shortcutsOpen
>
	{#snippet railEnd()}
		{@render bell(true)}
		{#if canSeeSettings}
			<a
				href={resolve('/(app)/settings')}
				class="grid size-10 place-items-center rounded-lg text-rail-fg hover:bg-rail-raised hover:text-rail-fg-active {page.url.pathname.startsWith(
					'/settings'
				)
					? 'bg-rail-raised text-rail-fg-active'
					: ''}"
				aria-label="Settings"
				aria-current={page.url.pathname.startsWith('/settings') ? 'page' : undefined}
			>
				<Settings size={19} />
			</a>
		{/if}
		<div class="mt-1">{@render account('right')}</div>
	{/snippet}
	{#snippet topbar()}
		<!-- On phones the rail is a bottom bar: these live in the top bar instead. -->
		<div class="flex items-center gap-1 md:hidden">
			{@render bell(false)}
			{@render account('bottom')}
		</div>
	{/snippet}
	{@render children()}
</Workbench>

{#if data.user.impersonation}
	<!-- Always in view while impersonating (ADR-144). -->
	<div
		class="fixed bottom-20 left-1/2 z-50 flex max-w-[calc(100%-2rem)] -translate-x-1/2 items-center gap-3 rounded-full bg-warning py-1.5 pr-1.5 pl-4 text-sm font-medium text-white shadow-overlay md:bottom-4"
		role="status"
		data-testid="impersonation-banner"
		title="Started by {data.user.impersonation.adminName}: {data.user.impersonation.reason}"
	>
		<span class="truncate">Viewing as {data.user.displayName}</span>
		<form method="POST" action="/impersonation/end">
			<button
				type="submit"
				class="rounded-full bg-white/20 px-3 py-1 font-semibold hover:bg-white/30"
			>
				End
			</button>
		</form>
	</div>
{/if}

<CommandPalette
	{commands}
	bind:open={paletteOpen}
	bind:query={paletteQuery}
	{found}
	{searching}
	placeholder="Search tickets, clients, people… or run a command"
/>
