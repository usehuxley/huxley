<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { ArrowDownRight, ArrowUpRight, CircleAlert, Hourglass, Play } from '@lucide/svelte';
	import { Card } from '@usehuxley/ui';
	import SlotBars from '#lib/runs/SlotBars.svelte';
	import Spark from '#lib/runs/Spark.svelte';
	import { RANGES, ago, change, duration, percent } from '#lib/runs/format.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let s = $derived(data.stats);
	let rangeLabel = $derived(RANGES.find((r) => r.value === data.range)?.label ?? '');

	const SERIES = [
		{ key: 'succeeded', label: 'Succeeded', color: 'var(--color-success)' },
		{ key: 'failed', label: 'Failed', color: 'var(--color-danger)' },
		{ key: 'cancelled', label: 'Cancelled', color: 'var(--color-warning)' },
		{ key: 'active', label: 'Still going', color: 'var(--color-accent)' }
	];
	let slots = $derived(
		s.series.map((x) => ({
			at: x.at,
			values: {
				succeeded: x.succeeded,
				failed: x.failed,
				cancelled: x.cancelled,
				active: x.active
			}
		}))
	);

	type Tile = {
		label: string;
		value: string;
		note: string;
		/** A change from the period before; `good` says which way is better. */
		delta?: { text: string; up: boolean; good: boolean } | null;
		tone?: 'danger' | 'accent';
		href?: string;
	};
	function delta(now: number, before: number, upIsGood: boolean): Tile['delta'] {
		const c = change(now, before);
		return c && c.text !== 'same as before' ? { ...c, good: c.up === upIsGood } : null;
	}
	function points(now: number | null | undefined, before: number | null | undefined) {
		if (now == null || before == null) return null;
		const d = Math.round((now - before) * 1000) / 10;
		if (d === 0) return null;
		return { text: `${d > 0 ? '+' : ''}${d} pts`, up: d > 0, good: d > 0 };
	}
	let tiles: Tile[] = $derived([
		{
			label: 'Runs',
			value: s.totals.runs.toLocaleString(),
			note: `${s.previous.runs.toLocaleString()} the period before`,
			delta: delta(s.totals.runs, s.previous.runs, true)
		},
		{
			label: 'Success rate',
			value: percent(s.successRate),
			note: `${s.totals.succeeded.toLocaleString()} succeeded`,
			delta: points(s.successRate, s.previousSuccessRate)
		},
		{
			label: 'Failures',
			value: s.totals.failed.toLocaleString(),
			note: `${data.failures.length === 6 ? '6+' : data.failures.length} distinct cause${data.failures.length === 1 ? '' : 's'}`,
			delta: delta(s.totals.failed, s.previous.failed, false),
			tone: s.totals.failed > 0 ? 'danger' : undefined,
			href: `${resolve('/(app)/runs')}?view=failures&range=${data.range}`
		},
		{
			label: 'Median run time',
			value: duration(s.totals.medianMs),
			note: `95% under ${duration(s.totals.p95Ms)}`,
			delta:
				s.totals.medianMs != null && s.previous.medianMs != null
					? delta(s.totals.medianMs, s.previous.medianMs, false)
					: null
		},
		{
			label: 'Running now',
			value: s.running.toLocaleString(),
			note: `${s.queued.toLocaleString()} queued`,
			tone: s.running > 0 ? 'accent' : undefined,
			href: `${resolve('/(app)/runs')}?view=all&status=running`
		},
		{
			label: 'Waiting',
			value: s.waiting.toLocaleString(),
			note: 'on an approval, timer or reply'
		}
	]);

	// The workflows table: busiest, most failures or slowest first.
	type Sort = 'runs' | 'failed' | 'slowest';
	let sort = $state<Sort>('runs');
	let showAll = $state(false);
	const SORTS: { value: Sort; label: string }[] = [
		{ value: 'runs', label: 'Busiest' },
		{ value: 'failed', label: 'Most Failures' },
		{ value: 'slowest', label: 'Slowest' }
	];
	let workflows = $derived(
		[...s.workflows]
			.sort((a, b) =>
				sort === 'failed'
					? b.failed - a.failed || b.runs - a.runs
					: sort === 'slowest'
						? (b.medianMs ?? -1) - (a.medianMs ?? -1)
						: b.runs - a.runs
			)
			.slice(0, showAll ? undefined : 10)
	);
	let maxTrigger = $derived(Math.max(1, ...s.triggers.map((t) => t.runs)));
	const TRIGGER_LABELS: Record<string, string> = {
		manual: 'Manual',
		schedule: 'Schedule',
		webhook: 'Webhook',
		event: 'Event',
		form: 'Form',
		poll: 'Poll',
		mcp_tool: 'MCP tool',
		subflow: 'Called by a workflow'
	};
	function rate(succeeded: number, failed: number): number | null {
		return succeeded + failed > 0 ? succeeded / (succeeded + failed) : null;
	}
</script>

<PageTitle title="Engine Overview" />

<!-- eslint-disable svelte/no-navigation-without-resolve -- links are resolve() plus a query string -->
<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Overview</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Runs of published workflows you can see, {rangeLabel.toLowerCase()}. Test runs of drafts
				aren't counted.
			</p>
		</div>
		<nav class="ml-auto flex gap-1.5" aria-label="Period">
			{#each RANGES as r (r.value)}
				<a
					href={resolve('/(app)/engine') + `?range=${r.value}`}
					aria-current={data.range === r.value ? 'page' : undefined}
					class="rounded-full border px-3 py-1 text-sm font-medium {data.range === r.value
						? 'border-accent bg-accent-soft text-accent'
						: 'border-border text-fg-muted hover:text-fg'}"
				>
					{r.label}
				</a>
			{/each}
		</nav>
	</div>

	{#if data.queue?.delayed}
		<div
			role="alert"
			class="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-card bg-warning-soft px-3.5 py-2.5 text-[13.5px] text-warning"
		>
			<CircleAlert size={16} class="shrink-0" />
			<p class="min-w-0 flex-1">
				<span class="font-semibold">Workflow jobs are waiting for workers.</span>
				The oldest has waited {duration(data.queue.oldestDueSecs * 1000)}. Runs, timers and
				schedules wait with it until a worker is back.
			</p>
			{#if data.queue.detail}
				<a href={resolve('/(app)/settings/jobs')} class="font-semibold hover:underline">
					See the Queue
				</a>
			{/if}
		</div>
	{/if}

	<ul class="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-6" aria-label="Engine numbers">
		{#each tiles as tile (tile.label)}
			<li class="rounded-card border border-border bg-surface px-4 py-3">
				{#snippet body()}
					<p class="text-[12.5px] font-semibold text-fg-subtle">{tile.label}</p>
					<p
						class="text-[28px] leading-tight font-extrabold tracking-tight tabular-nums {tile.tone ===
						'danger'
							? 'text-danger'
							: tile.tone === 'accent'
								? 'text-accent'
								: 'text-fg'}"
					>
						{tile.value}
					</p>
					<p class="flex flex-wrap items-center gap-x-2 text-[12.5px] text-fg-subtle">
						{#if tile.delta}
							<span
								class="inline-flex items-center font-semibold {tile.delta.good
									? 'text-success'
									: 'text-danger'}"
							>
								{#if tile.delta.up}<ArrowUpRight size={13} />{:else}<ArrowDownRight
										size={13}
									/>{/if}{tile.delta.text}
							</span>
						{/if}
						<span>{tile.note}</span>
					</p>
				{/snippet}
				{#if tile.href}
					<a href={tile.href} class="block hover:opacity-80">{@render body()}</a>
				{:else}
					{@render body()}
				{/if}
			</li>
		{/each}
	</ul>

	<Card title="Runs Over Time">
		{#if s.totals.runs === 0}
			<p class="text-sm text-fg-muted">No runs in this period.</p>
		{:else}
			<SlotBars
				{slots}
				series={SERIES}
				slotSeconds={s.slotSeconds}
				label={`Runs per slot, ${rangeLabel.toLowerCase()}`}
			/>
		{/if}
	</Card>

	<div class="grid items-start gap-4 lg:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)]">
		<Card title="Top Failures" description="Failed runs grouped by the step that failed and why.">
			{#snippet actions()}
				<a
					href={resolve('/(app)/runs') + `?view=failures&range=${data.range}`}
					class="text-sm font-semibold text-accent hover:underline"
				>
					All Failures
				</a>
			{/snippet}
			{#if data.failures.length === 0}
				<p class="text-sm text-fg-muted">Nothing failed. Nice.</p>
			{:else}
				<ul class="-mx-5 -my-4 divide-y divide-border" aria-label="Top failures">
					{#each data.failures as g (g.key)}
						<li>
							<a
								href={resolve('/(app)/runs') + `?view=failures&range=${data.range}&group=${g.key}`}
								class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-3 px-5 py-2.5 hover:bg-surface-sunken"
							>
								<span
									class="flex size-8 items-center justify-center rounded-control bg-danger-soft text-danger"
								>
									<CircleAlert size={16} />
								</span>
								<span class="min-w-0">
									<span class="block truncate text-sm font-semibold text-fg">
										{g.workflowName}
										{#if g.stepId}<span class="font-normal text-fg-subtle">
												at {g.stepId}
											</span>{/if}
									</span>
									<span class="block truncate text-xs text-fg-subtle">{g.message}</span>
								</span>
								<span class="flex flex-col items-end gap-1">
									<span
										class="rounded-full bg-danger px-1.5 text-[11px] font-bold text-danger-fg tabular-nums"
									>
										{g.count}×
									</span>
									<span class="text-[11px] text-fg-subtle">{ago(g.lastAt)}</span>
								</span>
							</a>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>

		<Card title="Running Now">
			{#if s.active.length === 0}
				<p class="text-sm text-fg-muted">Nothing is running.</p>
			{:else}
				<ul class="-mx-5 -my-4 divide-y divide-border" aria-label="Running now">
					{#each s.active as run (run.id)}
						<li>
							<a
								href={resolve('/(app)/runs/[id]', { id: run.id })}
								class="flex items-center gap-3 px-5 py-2.5 hover:bg-surface-sunken"
							>
								<span
									class="flex size-8 items-center justify-center rounded-control {run.stepStatus ===
									'waiting'
										? 'bg-warning-soft text-warning'
										: 'bg-accent-soft text-accent'}"
								>
									{#if run.stepStatus === 'waiting'}<Hourglass size={15} />{:else}<Play
											size={15}
											class={run.status === 'running' ? 'animate-pulse' : ''}
										/>{/if}
								</span>
								<span class="min-w-0 flex-1">
									<span class="block truncate text-sm font-semibold text-fg">
										{run.workflowName ?? 'Workflow'}
									</span>
									<span class="block truncate text-xs text-fg-subtle">
										{#if run.status === 'queued'}Queued{:else if run.stepId}{run.stepStatus ===
											'waiting'
												? 'Waiting at'
												: 'At'}
											<span class="font-mono">{run.stepId}</span>{:else}Starting{/if}
									</span>
								</span>
								<span class="text-xs text-fg-subtle tabular-nums">
									{ago(run.startedAt ?? run.createdAt)}
								</span>
							</a>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	</div>

	<div class="grid items-start gap-4 lg:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)]">
		<Card title="Workflows">
			{#snippet actions()}
				<div class="flex gap-1" role="radiogroup" aria-label="Order">
					{#each SORTS as o (o.value)}
						<button
							type="button"
							role="radio"
							aria-checked={sort === o.value}
							onclick={() => (sort = o.value)}
							class="rounded-control px-2 py-1 text-xs font-medium {sort === o.value
								? 'bg-accent-soft text-accent'
								: 'text-fg-muted hover:text-fg'}"
						>
							{o.label}
						</button>
					{/each}
				</div>
			{/snippet}
			{#if workflows.length === 0}
				<p class="text-sm text-fg-muted">No workflow ran in this period.</p>
			{:else}
				<div class="-mx-5 -my-4 overflow-x-auto">
					<table class="w-full text-sm" aria-label="Workflows">
						<thead class="text-left text-xs text-fg-subtle">
							<tr class="border-b border-border">
								<th scope="col" class="w-full px-5 py-2 font-semibold">Workflow</th>
								<th scope="col" class="px-2 py-2 text-right font-semibold">Runs</th>
								<th scope="col" class="px-2 py-2 font-semibold">Success</th>
								<th scope="col" class="px-2 py-2 text-right font-semibold">Failed</th>
								<th scope="col" class="px-2 py-2 text-right font-semibold">Median</th>
								<th scope="col" class="px-5 py-2 text-right font-semibold">Last run</th>
							</tr>
						</thead>
						<tbody class="divide-y divide-border">
							{#each workflows as w (w.workflowId)}
								{@const r = rate(w.succeeded, w.failed)}
								<tr class="whitespace-nowrap hover:bg-surface-sunken">
									<td class="max-w-0 px-5 py-2">
										<a
											href={resolve('/(app)/workflows/[id]', { id: w.workflowId })}
											class="block truncate font-semibold text-fg hover:underline"
										>
											{w.name}
										</a>
									</td>
									<td class="px-2 py-2 text-right tabular-nums">{w.runs.toLocaleString()}</td>
									<td class="px-2 py-2">
										<span class="flex items-center gap-2">
											<span class="h-1.5 w-14 overflow-hidden rounded-full bg-danger-soft">
												<span
													class="block h-full rounded-full bg-success"
													style:width="{(r ?? 0) * 100}%"
												></span>
											</span>
											<span class="text-xs text-fg-muted tabular-nums">{percent(r)}</span>
										</span>
									</td>
									<td
										class="px-2 py-2 text-right tabular-nums {w.failed > 0
											? 'font-semibold text-danger'
											: 'text-fg-subtle'}"
									>
										{w.failed.toLocaleString()}
									</td>
									<td class="px-2 py-2 text-right text-fg-muted tabular-nums">
										{duration(w.medianMs)}
									</td>
									<td class="px-5 py-2 text-right text-xs text-fg-subtle">{ago(w.lastRunAt)}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
				{#if s.workflows.length > 10}
					<button
						type="button"
						class="mt-6 text-sm font-semibold text-accent hover:underline"
						onclick={() => (showAll = !showAll)}
					>
						{showAll ? 'Show the Top 10' : `Show All ${s.workflows.length}`}
					</button>
				{/if}
			{/if}
		</Card>

		<div class="flex min-w-0 flex-col gap-4">
			<Card title="What Starts Runs">
				{#if s.triggers.length === 0}
					<p class="text-sm text-fg-muted">No runs in this period.</p>
				{:else}
					<ul class="flex flex-col gap-2.5" aria-label="Runs by trigger">
						{#each s.triggers as t (t.triggerType)}
							<li class="grid grid-cols-[7rem_minmax(0,1fr)_auto] items-center gap-3 text-sm">
								<span class="truncate text-fg">
									{TRIGGER_LABELS[t.triggerType] ?? t.triggerType}
								</span>
								<span class="h-2 overflow-hidden rounded-full bg-surface-sunken">
									<span
										class="block h-full rounded-full bg-accent"
										style:width="{(t.runs / maxTrigger) * 100}%"
									></span>
								</span>
								<span class="text-xs text-fg-muted tabular-nums">{t.runs.toLocaleString()}</span>
							</li>
						{/each}
					</ul>
				{/if}
			</Card>
			{#if data.failures.length > 0}
				<Card title="Failures by Cause">
					<ul class="flex flex-col gap-2" aria-label="Failure trend by cause">
						{#each data.failures.slice(0, 4) as g (g.key)}
							<li class="flex items-center justify-between gap-3 text-xs">
								<span class="min-w-0 truncate text-fg-muted">{g.workflowName}</span>
								<Spark
									values={g.series}
									width={96}
									label={`${g.count} failures of ${g.workflowName}`}
								/>
							</li>
						{/each}
					</ul>
				</Card>
			{/if}
		</div>
	</div>
</div>
