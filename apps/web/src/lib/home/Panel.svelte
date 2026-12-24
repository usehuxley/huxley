<!--
	A panel (sc-263): a live part of a staff dashboard, drawn with the
	viewer's own work: what needs them, their approvals, the runs they
	started, their links, or where to go first. It fills its grid cell and
	scrolls inside it. Without data (the designer), it shows what it is.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Button } from '@usehuxley/ui';
	import SlaBar from '#lib/tickets/SlaBar.svelte';
	import RunStatusBadge from '#lib/workflows/RunStatusBadge.svelte';
	import { ATTENTION } from '#lib/tickets/attention.ts';
	import { priorityOf } from '#lib/tickets/labels.ts';
	import { panelInfo } from './panels.ts';
	import type { PanelData } from './panels.server.ts';

	let {
		panel,
		title = null,
		data = null,
		now = Date.now()
	}: {
		panel: string;
		/** The cell's own title (else the panel's). */
		title?: string | null;
		/** What the panels need; none in the designer. */
		data?: PanelData | null;
		now?: number;
	} = $props();

	let info = $derived(panelInfo(panel));
	let heading = $derived(title || info?.title || 'Panel');

	let mine = $derived(data?.work?.mine ?? []);
	let attention = $derived(data?.work?.attention ?? {});
	let needing = $derived(mine.filter((t) => attention[t.id] && attention[t.id] !== 'new'));
	let unassigned = $derived(
		(data?.work?.queues ?? []).reduce((n, q) => n + q.unassigned, 0) +
			(data?.work?.team.length ?? 0)
	);

	const DOCS = 'https://docs.usehuxley.io';
	const START = [
		{
			title: 'Build a workflow',
			description: 'Start from a template, or from scratch in the visual editor or as YAML.',
			href: '/workflows',
			action: 'New Workflow'
		},
		{
			title: 'Connect your tools',
			description:
				'Install Microsoft 365, Slack and others from a pack registry, or import an API.',
			href: '/integrations',
			action: 'Add an Integration'
		},
		{
			title: 'Let AI help',
			description:
				'Describe what you need to the assistant, or connect an AI client like Claude Code.',
			href: '/assistant',
			action: 'Ask AI'
		},
		{
			title: 'Learn the basics',
			description:
				'A ten-minute tutorial: your first workflow, from draft to a form that starts it.',
			href: `${DOCS}/getting-started`,
			action: 'Read the Tutorial'
		}
	];
	const row = 'px-5 py-2.5 hover:bg-surface-sunken';
</script>

{#if !data}
	<div
		class="flex h-full flex-col gap-1 rounded-card border border-border bg-surface px-4 py-3"
		data-panel={panel}
	>
		<p class="text-sm font-semibold text-fg">{heading}</p>
		<p class="text-[12.5px] text-fg-muted">
			{info?.description ?? ''} Each person sees their own.
		</p>
	</div>
{:else if panel === 'work-summary'}
	<div class="grid grid-cols-2 items-start gap-3 lg:grid-cols-4" data-panel={panel}>
		{#each [{ label: 'Need attention', value: needing.length, hot: needing.length > 0, note: 'missed SLAs, replies, due soon' }, { label: 'Assigned to you', value: mine.length, hot: false, note: 'open tickets' }, { label: 'Unassigned', value: unassigned, hot: false, note: 'in your queues and teams' }, { label: 'Waiting on your approval', value: data.approvals.length, hot: false, note: 'workflow approvals' }] as stat (stat.label)}
			<div class="rounded-card border border-border bg-surface px-4 py-3">
				<p class="text-[12.5px] font-semibold text-fg-subtle">{stat.label}</p>
				<p
					class="text-[28px] leading-tight font-extrabold tracking-tight tabular-nums {stat.hot
						? 'text-danger'
						: 'text-fg'}"
				>
					{stat.value}
				</p>
				<p class="text-[12.5px] text-fg-subtle">{stat.note}</p>
			</div>
		{/each}
	</div>
{:else}
	<section
		class="flex h-full min-h-0 flex-col overflow-hidden rounded-card border border-border bg-surface shadow-card"
		aria-label={heading}
		data-panel={panel}
	>
		<header class="flex items-center justify-between gap-4 border-b border-border px-5 py-3">
			<h2 class="text-base font-semibold text-fg">{heading}</h2>
			{#if panel === 'needs-you'}
				<a
					href={resolve('/(app)/my-work')}
					class="text-sm font-semibold text-accent hover:underline"
				>
					All My Work
				</a>
			{:else if panel === 'links'}
				<a href={resolve('/(app)/links')} class="text-sm font-semibold text-accent hover:underline">
					All Links
				</a>
			{/if}
		</header>
		<div class="min-h-0 flex-1 overflow-y-auto">
			{#if panel === 'needs-you'}
				{#if mine.length === 0}
					<p class="px-5 py-4 text-sm text-fg-muted">Nothing is assigned to you. Enjoy it.</p>
				{:else}
					<ul class="divide-y divide-border" aria-label="Needs you now">
						{#each mine.slice(0, 8) as t (t.id)}
							{@const priority = priorityOf(t.priority)}
							{@const why = attention[t.id] ? ATTENTION[attention[t.id]] : undefined}
							<li>
								<a
									href={resolve('/(app)/tickets/[id]', { id: t.id })}
									class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-3 {row}"
								>
									<Badge tone={priority.tone}>{priority.short}</Badge>
									<span class="min-w-0">
										<span class="block truncate text-sm font-semibold text-fg">{t.title}</span>
										<span class="block truncate text-xs text-fg-subtle">
											{t.reference} · {t.orgName}{why ? ` · ${why.label}` : ''}
										</span>
									</span>
									<SlaBar
										createdAt={t.createdAt}
										dueAt={t.resolutionMet == null ? t.resolutionDueAt : null}
										paused={t.slaPaused}
										{now}
									/>
								</a>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if panel === 'approvals'}
				{#if data.approvals.length === 0}
					<p class="px-5 py-4 text-sm text-fg-muted">Nothing is waiting on your approval.</p>
				{:else}
					<ul class="divide-y divide-border" aria-label="Waiting on your approval">
						{#each data.approvals as a (a.id)}
							<li>
								<a
									href={resolve('/(app)/approvals/[id]', { id: a.id })}
									class="flex items-center gap-3 {row}"
								>
									<Badge tone="warning">Approval</Badge>
									<span class="min-w-0 flex-1">
										<span class="block truncate text-sm font-semibold text-fg">{a.title}</span>
										<span class="block truncate text-xs text-fg-subtle">
											{a.workflowName ?? 'Workflow'} · expires {new Date(
												a.expiresAt
											).toLocaleString()}
										</span>
									</span>
								</a>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if panel === 'my-runs'}
				{#if data.runs.length === 0}
					<p class="px-5 py-4 text-sm text-fg-muted">
						None lately. Actions you run, and workflows you start, show here.
					</p>
				{:else}
					<ul class="divide-y divide-border" aria-label="Runs you started">
						{#each data.runs as run (run.id)}
							<li>
								<a
									href={resolve('/(app)/runs/[id]', { id: run.id })}
									class="flex items-center gap-3 {row}"
								>
									<span class="min-w-0 flex-1">
										<span class="block truncate text-sm font-semibold text-fg">
											{run.workflowName}
										</span>
										<span class="block text-xs text-fg-subtle">
											{new Date(run.createdAt).toLocaleString()}
										</span>
									</span>
									<RunStatusBadge status={run.status} />
								</a>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if panel === 'links'}
				{#if data.links.length === 0}
					<p class="px-5 py-4 text-sm text-fg-muted">No links for your teams yet.</p>
				{:else}
					<ul class="divide-y divide-border" aria-label="Links">
						{#each data.links as l (l.id)}
							<li>
								<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- an outside link -->
								<a href={l.url} target="_blank" rel="noopener noreferrer" class="block {row}">
									<span class="block truncate text-sm font-semibold text-fg">{l.name}</span>
									{#if l.description}
										<span class="block truncate text-xs text-fg-subtle">{l.description}</span>
									{/if}
								</a>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if panel === 'get-started'}
				<ul class="flex flex-col divide-y divide-border px-5 text-sm" aria-label="Get started">
					{#each START as item (item.href)}
						<li class="flex items-center justify-between gap-4 py-3">
							<div class="min-w-0">
								<p class="font-medium text-fg">{item.title}</p>
								<p class="mt-0.5 text-fg-muted">{item.description}</p>
							</div>
							<Button href={item.href} size="sm">{item.action}</Button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	</section>
{/if}
