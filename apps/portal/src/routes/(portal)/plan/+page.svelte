<script lang="ts">
	import { enhance } from '$app/forms';
	import { Badge, Button, Card, EmptyState, Field, Input } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let plan = $derived(data.plan);
	const qLabel = (q: string | null | undefined) =>
		q ? `Q${q.slice(6)} ${q.slice(0, 4)}` : 'Not scheduled';
	const money = (a: string | number, currency = 'USD') => {
		try {
			return new Intl.NumberFormat(undefined, {
				style: 'currency',
				currency,
				maximumFractionDigits: 0
			}).format(Number(a));
		} catch {
			return `${currency} ${Math.round(Number(a))}`;
		}
	};
	const STATUS: Record<string, string> = {
		proposed: 'Waiting for your decision',
		approved: 'Approved',
		deferred: 'Deferred',
		declined: 'Declined',
		done: 'Done'
	};
	const tone = (s: string) =>
		s === 'approved' || s === 'done'
			? 'success'
			: s === 'proposed'
				? 'info'
				: s === 'declined'
					? 'danger'
					: 'warning';
	let waiting = $derived(
		plan.recommendations.filter((r) => r.status === 'proposed' || r.status === 'deferred')
	);
	let decided = $derived(
		plan.recommendations.filter((r) => r.status !== 'proposed' && r.status !== 'deferred')
	);
</script>

<svelte:head><title>Technology plan</title></svelte:head>

{#snippet rec(r: (typeof plan.recommendations)[number], decide: boolean)}
	<li class="flex flex-col gap-2 py-3">
		<div class="flex flex-wrap items-center gap-2">
			<span class="flex-1 font-medium text-fg">{r.title}</span>
			<Badge tone={tone(r.status)}>{STATUS[r.status] ?? r.status}</Badge>
		</div>
		{#if r.description}<p class="text-sm text-fg-muted">{r.description}</p>{/if}
		<p class="text-xs text-fg-subtle">
			{money(r.oneTimeCost, r.currency)} one-time{#if Number(r.recurringCost) > 0}, then {money(
					r.recurringCost,
					r.currency
				)} a month{/if}
			· {qLabel(r.targetQuarter)}{#if r.initiativeTitle}
				· {r.initiativeTitle}{/if}
		</p>
		{#if r.decidedByName && !decide}
			<p class="text-xs text-fg-subtle">
				{STATUS[r.status]} by {r.decidedByName}{#if r.decisionNote}: “{r.decisionNote}”{/if}
			</p>
		{/if}
		{#if decide}
			<form method="POST" class="flex flex-wrap items-end gap-2" use:enhance>
				<input type="hidden" name="id" value={r.id} />
				<Field label="Note (optional)" for="note-{r.id}" class="min-w-60 flex-1">
					<Input id="note-{r.id}" name="note" maxlength={4000} />
				</Field>
				<Button type="submit" name="decision" value="approve" variant="primary">Approve</Button>
				<Button type="submit" name="decision" value="defer">Not now</Button>
				<Button type="submit" name="decision" value="decline" variant="ghost">Decline</Button>
			</form>
			{#if form?.id === r.id && form.message}<p class="text-sm text-fg" role="status">
					{form.message}
				</p>{/if}
		{/if}
	</li>
{/snippet}

<div class="mx-auto flex max-w-5xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Technology plan</h1>

	<Card title="Roadmap" description="What's planned, by quarter.">
		{#if plan.initiatives.length === 0 && plan.quarters.every((q) => q.recommendations.length === 0)}
			<EmptyState title="Nothing planned yet" description="Your advisor adds plans here." />
		{:else}
			<ol class="grid gap-3 sm:grid-cols-2 lg:grid-cols-4" aria-label="Quarters">
				{#each plan.quarters as q (q.quarter)}
					<li class="rounded-control border border-border p-3">
						<p class="text-sm font-semibold text-fg">{qLabel(q.quarter)}</p>
						<p class="mb-2 text-xs text-fg-subtle">{money(q.oneTimeCost)}</p>
						<ul class="flex flex-col gap-1 text-sm text-fg">
							{#each q.initiatives as id (id)}
								<li>{plan.initiatives.find((i) => i.id === id)?.title}</li>
							{/each}
							{#each q.recommendations as id (id)}
								<li class="text-fg-muted">
									{plan.recommendations.find((r) => r.id === id)?.title}
								</li>
							{/each}
						</ul>
					</li>
				{/each}
			</ol>
		{/if}
	</Card>

	<Card title="Recommendations for your decision">
		{#if waiting.length === 0}
			<p class="text-sm text-fg-muted">Nothing is waiting for you.</p>
		{:else}
			<ul class="divide-y divide-border" aria-label="For your decision">
				{#each waiting as r (r.id)}{@render rec(r, true)}{/each}
			</ul>
		{/if}
	</Card>

	{#if decided.length > 0}
		<Card title="Decided">
			<ul class="divide-y divide-border" aria-label="Decided">
				{#each decided as r (r.id)}{@render rec(r, false)}{/each}
			</ul>
		</Card>
	{/if}
</div>
