<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { Badge, Card, EmptyState } from '@usehuxley/ui';
	import { formatDuration } from '#lib/tickets/duration.ts';
	import { STATUS } from '#lib/timesheets/status.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	const FILTERS = [
		{ value: 'submitted', label: 'To Review' },
		{ value: 'rejected', label: 'Rejected' },
		{ value: 'approved', label: 'Approved' }
	];
</script>

<PageTitle title="Timesheets" />

<div class="flex flex-col gap-6">
	<ModulePacksBanner
		module="workforce"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<header>
		<h1 class="text-2xl font-semibold text-fg">Timesheets</h1>
		<p class="mt-1 text-sm text-fg-muted">
			The timesheets of the people you lead. Approving one locks its time.
		</p>
	</header>
	<nav aria-label="Timesheet status" class="flex gap-2">
		<!-- eslint-disable svelte/no-navigation-without-resolve -- resolve() plus a query string -->
		{#each FILTERS as f (f.value)}
			<a
				href="{resolve('/(app)/timesheets')}?status={f.value}"
				aria-current={data.status === f.value ? 'page' : undefined}
				class="rounded-control px-3 py-1.5 text-sm {data.status === f.value
					? 'bg-surface-sunken font-medium text-fg'
					: 'text-fg-muted hover:text-fg'}"
			>
				{f.label}
			</a>
		{/each}
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
	</nav>
	<Card>
		{#if data.timesheets.length === 0}
			<EmptyState
				title={data.status === 'submitted' ? 'Nothing to review' : 'None'}
				description={data.status === 'submitted'
					? 'Submitted timesheets of people you lead show up here.'
					: ''}
			/>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Timesheets">
				{#each data.timesheets as t (t.id)}
					<li class="flex items-center justify-between gap-3 py-3 first:pt-0">
						<div>
							<a
								href={resolve('/(app)/timesheets/[id]', { id: t.id })}
								class="font-medium text-fg hover:underline"
							>
								{t.person}
							</a>
							<p class="text-xs text-fg-muted">
								{t.periodStart} to {t.periodEnd} · {formatDuration(t.totalMinutes) || 'nothing'}
							</p>
						</div>
						<Badge tone={STATUS[t.status]?.tone ?? 'neutral'}>
							{STATUS[t.status]?.label ?? t.status}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
	{#if data.manages}
		<p class="text-sm text-fg-muted">
			Periods are set in
			<a
				href={resolve('/(app)/settings/timesheets')}
				class="font-semibold text-accent hover:underline"
			>
				Settings → Timesheets
			</a>. Approved time is exported for payroll from
			<a href={resolve('/(app)/billing/payroll')} class="font-semibold text-accent hover:underline">
				Payroll Export
			</a>.
		</p>
	{/if}
</div>
