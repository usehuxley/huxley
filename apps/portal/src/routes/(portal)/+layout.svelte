<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import AnnouncementBanner from '#lib/notifications/AnnouncementBanner.svelte';
	import {
		Bell,
		BookOpen,
		Boxes,
		Building2,
		MonitorSmartphone,
		ChartColumn,
		CircleCheck,
		ClipboardList,
		FileText,
		Receipt,
		ScrollText,
		ShieldCheck,
		FilePenLine,
		FolderKanban,
		House,
		Presentation,
		ShoppingBag,
		Map as MapIcon,
		Ticket,
		UsersRound
	} from '@lucide/svelte';
	import { AppShell, Button, type NavItem } from '@usehuxley/ui';
	import { DEFAULT_BRANDING } from '#lib/branding.ts';
	import ThemeStyle from '#lib/ThemeStyle.svelte';
	import type { LayoutProps } from './$types';

	let { data, children }: LayoutProps = $props();
	let branding = $derived(data.me.branding ?? DEFAULT_BRANDING);

	// Parts of the portal follow what's turned on for their company.
	let nav: NavItem[] = $derived(
		[
			{ href: '/', label: 'Home', icon: House, module: null },
			{ href: '/tickets', label: 'Tickets', icon: Ticket, module: 'servicedesk' },
			{ href: '/requests', label: 'Request Something', icon: ClipboardList, module: null },
			{ href: '/assets', label: 'Devices', icon: Boxes, module: 'cmdb' },
			{ href: '/sites', label: 'Sites', icon: Building2, module: 'crm' },
			{ href: '/agent', label: 'Huxley Agent', icon: MonitorSmartphone, module: 'agents' },
			{ href: '/knowledge', label: 'Help Articles', icon: BookOpen, module: 'knowledge' },
			{ href: '/approvals', label: 'Approvals', icon: CircleCheck, module: 'approvals' },
			{ href: '/people', label: 'People', icon: UsersRound, module: 'people' },
			{ href: '/dashboards', label: 'Reports', icon: ChartColumn, module: 'dashboards' },
			{ href: '/projects', label: 'Projects', icon: FolderKanban, module: 'projects' },
			{ href: '/quotes', label: 'Quotes', icon: FileText, module: 'quotes' },
			{ href: '/storefront', label: 'Storefront', icon: ShoppingBag, module: 'storefront' },
			{ href: '/documents', label: 'Documents to Sign', icon: FilePenLine, module: 'signing' },
			{ href: '/invoices', label: 'Invoices', icon: Receipt, module: 'invoices' },
			{ href: '/compliance', label: 'Compliance', icon: ShieldCheck, module: 'compliance' },
			{ href: '/plan', label: 'Technology Plan', icon: MapIcon, module: 'plan' },
			{ href: '/reviews', label: 'Business Reviews', icon: Presentation, module: 'plan' },
			{ href: '/policies', label: 'Policies', icon: ScrollText, module: 'grc' }
		]
			.filter((item) =>
				item.module === 'approvals'
					? data.me.permissions.includes('portal.approval:decide')
					: item.module === 'agents'
						? data.me.permissions.includes('portal.agent:read') &&
							data.me.modules.includes('agents')
						: item.module === 'people'
							? data.me.permissions.includes('portal.contacts:manage')
							: item.module === 'dashboards'
								? data.me.permissions.includes('portal.dashboard:read')
								: item.module === 'projects'
									? data.me.permissions.includes('portal.project:read') &&
										data.me.modules.includes('projects')
									: item.module === 'quotes'
										? data.me.quotes
										: item.module === 'invoices'
											? data.me.permissions.includes('portal.invoice:read') &&
												data.me.modules.includes('billing')
											: item.module === 'compliance'
												? data.me.permissions.includes('portal.compliance:read') &&
													data.me.modules.includes('grc')
												: item.module === 'plan'
													? data.me.permissions.includes('portal.plan:read') &&
														data.me.modules.includes('advisory')
													: item.module === null || data.me.modules.includes(item.module)
			)
			.map((item) => ({ href: item.href, label: item.label, icon: item.icon }))
	);
</script>

<ThemeStyle css={branding.themeCss} />

<div>
	<AppShell brand={branding.name} logo={branding.logo} {nav} currentPath={page.url.pathname}>
		{#snippet topbar()}
			<a
				href={resolve('/(portal)/notifications')}
				class="relative inline-flex items-center text-fg-muted hover:text-fg"
				aria-label={data.unreadNotifications > 0
					? `Notifications, ${data.unreadNotifications} unread`
					: 'Notifications'}
			>
				<Bell size={18} />
				{#if data.unreadNotifications > 0}
					<span
						class="absolute -top-1.5 -right-2 rounded-full bg-accent px-1 text-[10px] leading-4 font-semibold text-accent-fg"
						data-testid="portal-unread-count"
					>
						{data.unreadNotifications > 99 ? '99+' : data.unreadNotifications}
					</span>
				{/if}
			</a>
			<a href={resolve('/(portal)/profile')} class="text-sm text-fg-muted hover:text-fg">
				{data.me.name} · {data.me.orgName}
			</a>
			<form method="POST" action="/logout">
				<Button type="submit" variant="ghost" size="sm">Sign Out</Button>
			</form>
		{/snippet}
		{#if data.banners.length}
			<div class="mx-auto mb-6 flex max-w-4xl flex-col gap-2">
				{#each data.banners as notice (notice.id)}
					<AnnouncementBanner {notice} />
				{/each}
			</div>
		{/if}
		{@render children()}
	</AppShell>
</div>

{#if data.me.impersonatedBy}
	<!-- Always in view while staff view the portal as this contact (ADR-144). -->
	<div
		class="fixed bottom-4 left-1/2 z-50 flex max-w-[calc(100%-2rem)] -translate-x-1/2 items-center gap-3 rounded-full bg-warning py-1.5 pr-1.5 pl-4 text-sm font-medium text-white shadow-overlay"
		role="status"
		data-testid="impersonation-banner"
		title="Opened by {data.me.impersonatedBy}. Read-only."
	>
		<span class="truncate">Viewing as {data.me.name} (read-only)</span>
		<form method="POST" action="/logout?impersonation=1">
			<button
				type="submit"
				class="rounded-full bg-white/20 px-3 py-1 font-semibold hover:bg-white/30"
			>
				End
			</button>
		</form>
	</div>
{/if}
