<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import { scoreTone } from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Alignment reviews · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Alignment reviews
		</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			Clients checked against your standards. Start one from a client's advisory page.
		</p>
	</div>
	<form method="GET" class="flex flex-wrap items-center gap-3">
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="mine" checked={data.filters.mine} /> Assigned to me
		</label>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="all" checked={data.filters.all} /> Include finished
		</label>
		<Button type="submit">Show</Button>
	</form>
	<Card>
		{#if data.reviews.length === 0}
			<EmptyState title="No reviews" description="Nothing open matches." />
		{:else}
			<ul class="divide-y divide-border" aria-label="Alignment reviews">
				{#each data.reviews as r (r.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/advisory/alignment-reviews/[id]', { id: r.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{r.title}
							</a>
							<p class="text-xs text-fg-subtle">
								{r.orgName}{#if r.assigneeName}
									· {r.assigneeName}{/if}{#if r.dueOn}
									· due {r.dueOn}{/if}
							</p>
						</div>
						{#if r.status === 'open'}
							{#if r.overdue}<Badge tone="danger">Overdue</Badge>{/if}
							<Badge tone="info">{r.answered} of {r.items} answered</Badge>
						{:else if r.status === 'completed'}
							<Badge tone={scoreTone(r.score)}>
								{r.score == null ? 'Done' : `${Math.round(r.score)}%`}
							</Badge>
						{:else}
							<Badge>Cancelled</Badge>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
