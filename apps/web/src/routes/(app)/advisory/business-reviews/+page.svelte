<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const STATUS: Record<string, string> = {
		preparing: 'Preparing',
		ready: 'Ready',
		delivered: 'Delivered',
		cancelled: 'Cancelled'
	};
	const tone = (s: string) => (s === 'ready' ? 'success' : s === 'preparing' ? 'info' : 'neutral');
</script>

<svelte:head>
	<title>Business reviews · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Business reviews
		</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			QBRs, EBRs and security reviews. The cadence prepares them ahead of time; start one by hand
			from a client's advisory page.
		</p>
	</div>
	<form method="GET" class="flex flex-wrap items-center gap-3">
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="mine" checked={data.filters.mine} /> Mine
		</label>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="all" checked={data.filters.all} /> Include delivered
		</label>
		<Button type="submit">Show</Button>
	</form>
	<Card>
		{#if data.reviews.length === 0}
			<EmptyState title="No reviews" description="Nothing coming up matches." />
		{:else}
			<ul class="divide-y divide-border" aria-label="Business reviews">
				{#each data.reviews as r (r.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/advisory/business-reviews/[id]', { id: r.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{r.title}
							</a>
							<p class="text-xs text-fg-subtle">
								{r.orgName} · {r.templateName}{#if r.ownerName}
									· {r.ownerName}{/if}
								{#if r.meetingAt}
									· meeting {new Date(r.meetingAt).toLocaleString()}{:else if r.dueOn}
									· due {r.dueOn}{/if}
							</p>
						</div>
						<Badge tone={tone(r.status)}>{STATUS[r.status]}</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
