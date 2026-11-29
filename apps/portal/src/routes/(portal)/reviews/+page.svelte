<script lang="ts">
	import { resolve } from '$app/paths';
	import { Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head><title>Business reviews</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Business reviews</h1>
	<Card>
		{#if data.reviews.length === 0}
			<EmptyState
				title="None yet"
				description="Reviews with your advisor show here once they're held."
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Business reviews">
				{#each data.reviews as r (r.id)}
					<li class="py-2.5">
						<a
							href={resolve('/(portal)/reviews/[id]', { id: r.id })}
							class="font-medium text-fg hover:underline"
						>
							{r.title}
						</a>
						<p class="text-xs text-fg-subtle">
							{r.templateName} · {r.periodStart} to {r.periodEnd}{#if r.deliveredAt}
								· held {new Date(r.deliveredAt).toLocaleDateString()}{/if}
						</p>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
