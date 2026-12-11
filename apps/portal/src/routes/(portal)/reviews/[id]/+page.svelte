<script lang="ts">
	import { resolve } from '$app/paths';
	import { Card } from '@usehuxley/ui';
	import ReviewSections from '#lib/advisory/ReviewSections.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.review);
	type Section = { kind: string; title: string; data: Record<string, unknown> };
	let sections = $derived((r.snapshot as { sections?: Section[] }).sections ?? []);
</script>

<svelte:head><title>{r.title}</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<div class="flex flex-wrap items-end gap-3">
		<div class="flex-1">
			<a href={resolve('/(portal)/reviews')} class="text-sm text-fg-muted hover:text-fg">
				Business Reviews
			</a>
			<h1 class="text-2xl font-semibold text-fg">{r.title}</h1>
			<p class="text-sm text-fg-subtle">{r.periodStart} to {r.periodEnd}</p>
		</div>
		<a
			href={resolve('/(portal)/reviews/[id]/pdf', { id: r.id })}
			class="inline-flex items-center rounded-control border border-border-strong px-3 py-2 text-sm font-medium text-fg hover:bg-surface-sunken"
		>
			Download PDF
		</a>
	</div>
	<Card><ReviewSections {sections} summary={r.summary} /></Card>
</div>
