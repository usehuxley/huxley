<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import {
		Braces,
		ChevronRight,
		CircleCheck,
		CircleDashed,
		CircleSlash,
		CircleX,
		Clock,
		ExternalLink,
		Globe,
		KeyRound,
		Lightbulb,
		Search,
		LoaderCircle,
		Sparkles,
		Timer,
		TriangleAlert,
		Workflow
	} from '@lucide/svelte';
	import { Button } from '@usehuxley/ui';
	import RunStatusBadge from '#lib/workflows/RunStatusBadge.svelte';
	import ExplainPanel from '#lib/runs/ExplainPanel.svelte';
	import RunGraph from '#lib/runs/RunGraph.svelte';
	import SlotBars from '#lib/runs/SlotBars.svelte';
	import Spark from '#lib/runs/Spark.svelte';
	import { explanations } from '#lib/runs/explain.svelte.ts';
	import { RANGES, ago, duration, runTime, shortId } from '#lib/runs/format.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	type Run = PageProps['data']['runs'][number];
	type Group = PageProps['data']['failures']['groups'][number];

	const STATUS_FILTERS = [
		{ value: '', label: 'All' },
		{ value: 'running', label: 'Running' },
		{ value: 'failed', label: 'Failed' },
		{ value: 'succeeded', label: 'Succeeded' },
		{ value: 'cancelled', label: 'Cancelled' }
	];
	let rangeLabel = $derived(RANGES.find((r) => r.value === data.range)?.label.toLowerCase() ?? '');
	let base = resolve('/(app)/runs');

	/** The page's URL with these query parameters (empty ones left out). */
	function href(params: Record<string, string | undefined>): string {
		const q = Object.entries(params)
			.filter((e): e is [string, string] => !!e[1])
			.map(([k, v]) => `${k}=${encodeURIComponent(v)}`)
			.join('&');
		return q ? `${base}?${q}` : base;
	}
	function allHref(params: { status?: string; run?: string; before?: string }): string {
		return href({ status: params.status, q: data.q, before: params.before, run: params.run });
	}
	function failuresHref(params: { range?: string; group?: string; run?: string }): string {
		return href({
			view: 'failures',
			range: params.range ?? data.range,
			q: data.q,
			group: params.group,
			run: params.run
		});
	}

	function took(start: string | null | undefined, end: string | null | undefined): number | null {
		return start && end ? Math.max(0, new Date(end).getTime() - new Date(start).getTime()) : null;
	}
	function workflowName(run: Run): string {
		return (run.workflowId && data.workflowNames[run.workflowId]) || 'Workflow';
	}
	/** An icon for what kind of failure it is. */
	function failureIcon(g: { kind?: string | null; code?: string | null; message: string }) {
		const text = `${g.code ?? ''} ${g.message}`.toLowerCase();
		if (text.includes('429') || text.includes('rate limit')) return Clock;
		if (/\b(401|403)\b|unauthori|credential|forbidden/.test(text) || g.kind === 'auth')
			return KeyRound;
		if (g.kind === 'timeout' || text.includes('timed out')) return Timer;
		if (g.kind === 'expression') return Braces;
		if (g.kind === 'http' || g.kind === 'connection') return Globe;
		return TriangleAlert;
	}
	/** Failures in the last 24 hours, from a group's slots. */
	function lastDay(g: Group): number {
		const since = Date.now() - 86_400_000;
		const slot = data.failures.slotSeconds * 1000;
		const start = new Date(data.failures.since).getTime();
		return g.series.reduce((n, v, i) => (start + (i + 1) * slot > since ? n + v : n), 0);
	}

	// The selected run's step shown under the graph: the failed one first.
	let sel = $derived(data.selected);
	let failure = $derived(sel?.insight.failure ?? null);
	let pickedStep = $state<string | null>(null);
	let pickedFor = $state<string | null>(null);
	let stepId = $derived(
		pickedFor === sel?.run.id && pickedStep ? pickedStep : (failure?.stepId ?? null)
	);
	function pick(id: string) {
		pickedFor = sel?.run.id ?? null;
		pickedStep = id;
	}
	let stepRuns = $derived(sel?.run.steps.filter((s) => s.stepId === stepId) ?? []);
	let shownStep = $derived(stepRuns.find((s) => s.status === 'failed') ?? stepRuns.at(-1));
	let ranBefore = $derived.by(() => {
		if (!sel || !failure?.stepKey) return 0;
		const i = sel.run.steps.findIndex((s) => s.stepKey === failure?.stepKey);
		return i < 0 ? 0 : new Set(sel.run.steps.slice(0, i).map((s) => s.stepId)).size;
	});

	function json(value: unknown): string {
		const text = JSON.stringify(value, null, 2) ?? '';
		return text.length > 6000 ? `${text.slice(0, 6000)}\n…` : text;
	}
	function spilled(value: unknown): boolean {
		return typeof value === 'object' && value !== null && '$spilled' in value;
	}
	let lastRun = $derived(data.runs.at(-1));

	// Searching as you type: the form is sent once typing pauses.
	let searchForm = $state<HTMLFormElement>();
	let searchTimer: ReturnType<typeof setTimeout> | undefined;
	function searchSoon() {
		clearTimeout(searchTimer);
		searchTimer = setTimeout(() => searchForm?.requestSubmit(), 300);
	}
</script>

<PageTitle title={data.view === 'failures' ? 'Failures' : 'Runs'} />

<!-- eslint-disable svelte/no-navigation-without-resolve -- links are resolve() plus a query string -->
<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none lg:flex-row">
	<aside
		class="flex max-h-[55vh] shrink-0 flex-col border-b border-border bg-surface lg:max-h-none lg:w-[400px] lg:border-r lg:border-b-0"
		aria-label="Run list"
	>
		<div class="flex items-baseline justify-between gap-3 px-5 pt-5">
			<h1 class="text-[22px] leading-tight font-extrabold tracking-tight text-fg">Runs</h1>
			{#if data.view === 'failures'}
				<p class="text-xs text-fg-subtle">
					{data.failures.failedRuns.toLocaleString()} failed · {data.failures.groups.length} cause{data
						.failures.groups.length === 1
						? ''
						: 's'}
				</p>
			{/if}
		</div>
		<nav class="mt-3 flex gap-1 px-5" aria-label="View">
			<a
				href={allHref({})}
				aria-current={data.view === 'all' ? 'page' : undefined}
				class="rounded-control px-3 py-1.5 text-sm font-semibold {data.view === 'all'
					? 'bg-surface-sunken text-fg'
					: 'text-fg-muted hover:text-fg'}"
			>
				All Runs
			</a>
			<a
				href={failuresHref({})}
				aria-current={data.view === 'failures' ? 'page' : undefined}
				class="flex items-center gap-1.5 rounded-control px-3 py-1.5 text-sm font-semibold {data.view ===
				'failures'
					? 'bg-surface-sunken text-fg'
					: 'text-fg-muted hover:text-fg'}"
			>
				Failures
				{#if data.failures.failedRuns > 0}
					<span
						class="rounded-full bg-danger px-1.5 text-[11px] leading-[18px] font-bold text-danger-fg tabular-nums"
					>
						{data.failures.failedRuns}
					</span>
				{/if}
			</a>
		</nav>
		<div class="flex flex-wrap gap-1.5 border-b border-border px-5 py-3">
			{#if data.view === 'failures'}
				{#each RANGES as r (r.value)}
					<a
						href={failuresHref({ range: r.value })}
						aria-current={data.range === r.value ? 'page' : undefined}
						class="rounded-full border px-2.5 py-0.5 text-xs font-medium {data.range === r.value
							? 'border-danger/50 bg-danger-soft text-danger'
							: 'border-border text-fg-muted hover:text-fg'}"
					>
						{r.label}
					</a>
				{/each}
			{:else}
				{#each STATUS_FILTERS as f (f.value)}
					<a
						href={allHref({ status: f.value })}
						aria-current={data.status === f.value ? 'page' : undefined}
						class="rounded-full border px-2.5 py-0.5 text-xs font-medium {data.status === f.value
							? 'border-accent bg-accent-soft text-accent'
							: 'border-border text-fg-muted hover:text-fg'}"
					>
						{f.label}
					</a>
				{/each}
			{/if}
		</div>
		<form
			method="GET"
			action={base}
			class="border-b border-border px-5 py-2.5"
			role="search"
			data-sveltekit-keepfocus
			data-sveltekit-replacestate
			bind:this={searchForm}
		>
			{#if data.view === 'failures'}
				<input type="hidden" name="view" value="failures" />
				<input type="hidden" name="range" value={data.range} />
			{:else if data.status}
				<input type="hidden" name="status" value={data.status} />
			{/if}
			<label class="relative block">
				<span class="sr-only">Search by workflow name</span>
				<Search
					size={15}
					class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-subtle"
				/>
				<input
					type="search"
					name="q"
					value={data.q}
					placeholder="Search by workflow name"
					autocomplete="off"
					class="h-8 w-full rounded-control border border-border bg-surface-sunken pr-2 pl-8 text-sm text-fg placeholder:text-fg-subtle focus:border-accent focus:outline-none"
					oninput={searchSoon}
				/>
			</label>
		</form>

		<div class="min-h-0 flex-1 overflow-y-auto">
			{#if data.view === 'failures'}
				{#if data.failures.groups.length === 0}
					<p class="px-5 py-6 text-sm text-fg-muted">
						{data.q
							? `No failures of a workflow matching “${data.q}” ${rangeLabel}.`
							: `No failures ${rangeLabel}.`}
					</p>
				{:else}
					<ul class="flex flex-col gap-1 p-2" aria-label="Failures">
						{#each data.failures.groups as g (g.key)}
							{@const Icon = failureIcon(g)}
							{@const current = data.group?.key === g.key}
							<li>
								<a
									href={failuresHref({ group: g.key })}
									data-sveltekit-noscroll
									aria-current={current ? 'true' : undefined}
									class="grid grid-cols-[auto_minmax(0,1fr)_auto] gap-3 rounded-card border px-3 py-2.5 {current
										? 'border-danger/50 bg-danger-soft'
										: 'border-transparent hover:bg-surface-sunken'}"
								>
									<span
										class="flex size-8 items-center justify-center rounded-control bg-danger-soft text-danger"
									>
										<Icon size={16} />
									</span>
									<span class="min-w-0">
										<span class="block truncate text-sm font-semibold text-fg">
											{g.workflowName}
										</span>
										{#if g.stepId}
											<span class="block truncate text-xs text-fg-subtle">at {g.stepId}</span>
										{/if}
										<span class="mt-0.5 line-clamp-2 text-xs text-fg-muted">{g.message}</span>
									</span>
									<span class="flex flex-col items-end gap-1.5">
										<span
											class="rounded-full bg-danger px-1.5 text-[11px] leading-[18px] font-bold text-danger-fg tabular-nums"
										>
											{g.count}×
										</span>
										<Spark values={g.series} label={`${g.count} failures ${rangeLabel}`} />
										<span class="text-[11px] text-fg-subtle">{ago(g.lastAt)}</span>
									</span>
								</a>
							</li>
						{/each}
					</ul>
				{/if}
			{:else if data.runs.length === 0}
				<p class="px-5 py-6 text-sm text-fg-muted">
					{data.q ? `No runs of a workflow matching “${data.q}”.` : 'No runs.'}
				</p>
			{:else}
				<ul class="flex flex-col gap-0.5 p-2" aria-label="Runs">
					{#each data.runs as run (run.id)}
						{@const current = sel?.run.id === run.id}
						<li>
							<a
								href={allHref({ status: data.status, run: run.id })}
								data-sveltekit-noscroll
								aria-current={current ? 'true' : undefined}
								class="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-3 rounded-card border px-3 py-2 {current
									? 'border-accent/50 bg-accent-soft'
									: 'border-transparent hover:bg-surface-sunken'}"
							>
								{#if run.status === 'failed'}
									<CircleX size={18} class="text-danger" aria-label="Failed" />
								{:else if run.status === 'succeeded'}
									<CircleCheck size={18} class="text-success" aria-label="Succeeded" />
								{:else if run.status === 'running'}
									<LoaderCircle size={18} class="animate-spin text-accent" aria-label="Running" />
								{:else if run.status === 'cancelled'}
									<CircleSlash size={18} class="text-warning" aria-label="Cancelled" />
								{:else}
									<CircleDashed size={18} class="text-fg-subtle" aria-label="Queued" />
								{/if}
								<span class="min-w-0">
									<span class="block truncate text-sm font-semibold text-fg">
										{workflowName(run)}
									</span>
									<span class="block truncate text-xs text-fg-subtle">
										{run.workflowVersion ? `v${run.workflowVersion}` : 'test'} · {run.triggerType}
										{#if run.status === 'failed' && typeof run.error?.message === 'string'}
											· <span class="text-danger">{run.error.message}</span>
										{/if}
									</span>
								</span>
								<span class="flex flex-col items-end text-[11px] text-fg-subtle tabular-nums">
									<span>{ago(run.createdAt)}</span>
									<span>{duration(took(run.startedAt, run.finishedAt))}</span>
								</span>
							</a>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
		{#if data.view === 'all' && (data.before || (data.runs.length === data.pageSize && lastRun))}
			<nav
				class="flex items-center justify-between gap-3 border-t border-border px-5 py-2.5 text-sm"
				aria-label="Pages"
			>
				{#if data.before}
					<a
						href={allHref({ status: data.status })}
						class="font-semibold text-accent hover:underline"
					>
						← Newest
					</a>
				{:else}<span></span>{/if}
				{#if data.runs.length === data.pageSize && lastRun}
					<a
						href={allHref({ status: data.status, before: lastRun.id })}
						class="font-semibold text-accent hover:underline"
					>
						Older Runs →
					</a>
				{/if}
			</nav>
		{/if}
	</aside>

	<section class="min-w-0 flex-1 overflow-y-auto bg-bg px-4 py-6 md:px-8" aria-label="Run details">
		{#if data.view === 'failures' && data.group}
			{@const g = data.group}
			<header class="flex flex-col gap-3 sm:flex-row sm:items-start">
				<div class="min-w-0 flex-1">
					<h2 class="flex flex-wrap items-center gap-x-2 text-xl font-bold text-fg">
						{g.workflowName}
						{#if g.stepId}
							<ChevronRight size={18} class="text-fg-subtle" />
							<span class="font-mono text-danger">{g.stepId}</span>
						{/if}
					</h2>
					<p class="mt-1 text-sm text-fg-subtle">
						{g.count} failure{g.count === 1 ? '' : 's'}
						{rangeLabel} · {lastDay(g)} in the last 24h · first {ago(g.firstAt)}, last {ago(
							g.lastAt
						)}
					</p>
				</div>
				{@render actions(g.workflowId)}
			</header>
			{@render failureFacts()}
		{:else if data.view === 'all' && sel}
			<header class="flex flex-col gap-3 sm:flex-row sm:items-start">
				<div class="min-w-0 flex-1">
					<h2 class="flex flex-wrap items-center gap-2 text-xl font-bold text-fg">
						{sel.workflowName}
						<RunStatusBadge status={sel.run.status} />
					</h2>
					<p class="mt-1 text-sm text-fg-subtle">
						Run {shortId(sel.run.id)} · {sel.run.workflowVersion
							? `version ${sel.run.workflowVersion}`
							: 'test run of the draft'} · started by {sel.run.triggerType} · {runTime(
							sel.run.createdAt
						)}
						{#if sel.run.finishedAt}· took {duration(
								took(sel.run.startedAt, sel.run.finishedAt)
							)}{/if}
					</p>
				</div>
				{@render actions(sel.run.workflowId)}
			</header>
			{#if failure}
				{@render failureFacts()}
			{:else}
				{@render graphCard()}
			{/if}
		{:else}
			<div class="flex h-full flex-col items-center justify-center gap-2 text-center">
				<Workflow size={28} class="text-fg-subtle" />
				<p class="text-sm text-fg-muted">
					{data.view === 'failures'
						? `Nothing failed ${rangeLabel}.`
						: 'Pick a run to see where it went.'}
				</p>
			</div>
		{/if}
	</section>
</div>

{#snippet actions(workflowId: string | null | undefined)}
	<div class="flex flex-wrap gap-2">
		{#if sel && sel.run.status === 'failed'}
			<Button size="sm" variant="primary" onclick={() => sel && explanations.show(sel.run.id)}>
				<Sparkles size={15} /> Explain with AI
			</Button>
		{/if}
		{#if sel}
			<Button size="sm" href={resolve('/(app)/runs/[id]', { id: sel.run.id })}>
				<ExternalLink size={14} /> Open Run
			</Button>
		{/if}
		{#if workflowId}
			<Button size="sm" href={resolve('/(app)/workflows/[id]', { id: workflowId })}>
				<Workflow size={14} /> Open Workflow
			</Button>
		{/if}
	</div>
{/snippet}

{#snippet failureFacts()}
	<div class="mt-5 flex flex-col gap-4">
		{#if failure?.hint}
			<p
				class="flex items-start gap-2.5 rounded-card border border-warning/40 bg-warning-soft px-4 py-3 text-sm text-fg"
			>
				<Lightbulb size={17} class="mt-0.5 shrink-0 text-warning" />
				{failure.hint}
			</p>
		{/if}
		{#if sel}<ExplainPanel runId={sel.run.id} />{/if}
		{#if failure}
			<section class="rounded-card border border-border bg-surface px-5 py-4">
				<h3 class="text-xs font-semibold tracking-wide text-fg-subtle uppercase">
					What {failure.stepId ? 'the step' : 'the run'} said
				</h3>
				<p class="mt-2 font-semibold break-words text-fg">{failure.message}</p>
				{#if failure.code}
					<p
						class="mt-3 rounded-control border border-border bg-surface-sunken px-3 py-2 font-mono text-xs text-fg-muted"
					>
						{failure.code}
					</p>
				{/if}
			</section>
		{/if}
		{@render graphCard()}
		{#if data.view === 'failures' && data.group}
			{@render whenItHappened(data.group)}
		{/if}
	</div>
{/snippet}

{#snippet graphCard()}
	{#if sel}
		<section
			class="overflow-hidden rounded-card border border-border bg-surface {failure ? '' : 'mt-5'}"
		>
			<header class="flex items-center justify-between gap-3 px-5 py-3">
				<h3 class="text-xs font-semibold tracking-wide text-fg-subtle uppercase">
					{failure ? 'Where it broke' : 'Where it went'} · {data.view === 'failures' &&
					data.group?.runs[0]?.id === sel.run.id
						? 'latest run'
						: `run ${shortId(sel.run.id)}`}
				</h3>
				{#if failure?.stepKey}
					<p class="text-xs text-fg-subtle">
						{ranBefore} step{ranBefore === 1 ? '' : 's'} ran before it stopped
					</p>
				{/if}
			</header>
			<div class="border-y border-border">
				{#if sel.insight.document}
					{#key sel.run.id}
						<RunGraph
							document={sel.insight.document}
							steps={sel.run.steps}
							runStatus={sel.run.status}
							focus={failure?.stepId}
							selected={stepId}
							onselect={pick}
						/>
					{/key}
				{/if}
			</div>
			{#if shownStep}
				<div class="px-5 py-4" aria-label="Step details">
					<p class="flex flex-wrap items-center gap-2 text-sm">
						<span class="font-mono font-semibold text-fg">{shownStep.stepKey}</span>
						<span class="text-fg-subtle">{shownStep.stepType}</span>
						<RunStatusBadge status={shownStep.status} />
						{#if shownStep.attempt > 1}<span class="text-xs text-fg-subtle">
								attempt {shownStep.attempt}
							</span>{/if}
						<span class="ml-auto text-xs text-fg-subtle tabular-nums">
							{duration(took(shownStep.startedAt, shownStep.finishedAt))}
						</span>
					</p>
					<div class="mt-3 grid gap-3 md:grid-cols-2">
						{#if shownStep.input !== null && shownStep.input !== undefined}
							<div>
								<p class="text-xs font-medium text-fg-muted">Input</p>
								{#if spilled(shownStep.input)}
									<p class="mt-1 text-xs text-fg-muted">Too large to show here: open the run.</p>
								{:else}
									<pre
										class="mt-1 max-h-60 overflow-auto rounded-control bg-surface-sunken p-2 text-xs text-fg">{json(
											shownStep.input
										)}</pre>
								{/if}
							</div>
						{/if}
						{#if shownStep.error}
							<div>
								<p class="text-xs font-medium text-danger">Error</p>
								<pre
									class="mt-1 max-h-60 overflow-auto rounded-control bg-surface-sunken p-2 text-xs text-fg">{json(
										shownStep.error
									)}</pre>
							</div>
						{:else if shownStep.output !== null && shownStep.output !== undefined}
							<div>
								<p class="text-xs font-medium text-fg-muted">Output</p>
								{#if spilled(shownStep.output)}
									<p class="mt-1 text-xs text-fg-muted">Too large to show here: open the run.</p>
								{:else}
									<pre
										class="mt-1 max-h-60 overflow-auto rounded-control bg-surface-sunken p-2 text-xs text-fg">{json(
											shownStep.output
										)}</pre>
								{/if}
							</div>
						{/if}
					</div>
				</div>
			{:else if stepId}
				<p class="px-5 py-4 text-sm text-fg-muted">
					<span class="font-mono">{stepId}</span> didn't run.
				</p>
			{:else}
				<p class="px-5 py-3 text-xs text-fg-subtle">Select a step to see what went in and out.</p>
			{/if}
		</section>
	{/if}
{/snippet}

{#snippet whenItHappened(g: Group)}
	<section class="rounded-card border border-border bg-surface px-5 py-4">
		<header class="flex items-center justify-between gap-3">
			<h3 class="text-xs font-semibold tracking-wide text-fg-subtle uppercase">When It Happened</h3>
			<p class="text-xs text-fg-subtle">
				{rangeLabel}, {data.failures.slotSeconds >= 86_400
					? 'daily'
					: data.failures.slotSeconds >= 21_600
						? '6-hour'
						: 'hourly'} slots
			</p>
		</header>
		<div class="mt-3">
			<SlotBars
				slots={g.series.map((v, i) => ({
					at: new Date(
						new Date(data.failures.since).getTime() + i * data.failures.slotSeconds * 1000
					).toISOString(),
					values: { failed: v }
				}))}
				series={[{ key: 'failed', label: 'Failed', color: 'var(--color-danger)' }]}
				slotSeconds={data.failures.slotSeconds}
				height={72}
				label={`Failures of ${g.workflowName} ${rangeLabel}`}
			/>
		</div>
		<ul class="-mx-2 mt-4 flex flex-col" aria-label="Failed runs">
			{#each g.runs as r (r.id)}
				{@const current = sel?.run.id === r.id}
				<li>
					<a
						href={failuresHref({ group: g.key, run: r.id })}
						data-sveltekit-noscroll
						aria-current={current ? 'true' : undefined}
						class="grid grid-cols-[5rem_minmax(0,1fr)_auto_auto] items-center gap-3 rounded-control px-2 py-1.5 text-sm {current
							? 'bg-accent-soft'
							: 'hover:bg-surface-sunken'}"
					>
						<span class="font-mono text-xs text-fg-subtle">#{shortId(r.id)}</span>
						<span class="text-fg">{runTime(r.at)}</span>
						<span class="text-xs text-fg-muted tabular-nums">{duration(r.durationMs)}</span>
						<ChevronRight size={14} class="text-fg-subtle" />
					</a>
				</li>
			{/each}
		</ul>
		{#if g.count > g.runs.length}
			<p class="mt-2 text-xs text-fg-subtle">and {g.count - g.runs.length} more</p>
		{/if}
	</section>
{/snippet}
