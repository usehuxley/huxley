<script lang="ts">
	import { resolve } from '$app/paths';
	import { Button } from '@usehuxley/ui';
	import ReviewSections from '#lib/advisory/ReviewSections.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.review);
	type Section = { kind: string; title: string; data: Record<string, unknown> };
	let sections = $derived((r.snapshot as { sections?: Section[] }).sections ?? []);
	let at = $state(0);
	let last = $derived(Math.max(0, sections.length - 1));
	const go = (d: number) => (at = Math.min(last, Math.max(0, at + d)));
	function keys(e: KeyboardEvent) {
		if (e.key === 'ArrowRight' || e.key === 'PageDown' || e.key === ' ') go(1);
		if (e.key === 'ArrowLeft' || e.key === 'PageUp') go(-1);
	}
</script>

<svelte:head>
	<title>{r.title} · Presenting</title>
</svelte:head>
<svelte:window onkeydown={keys} />

<div class="fixed inset-0 z-50 flex flex-col bg-surface">
	<header class="flex items-center gap-3 border-b border-border px-6 py-3">
		<p class="flex-1 text-sm text-fg-muted">
			{r.orgName} · {r.title} · {at + 1} of {sections.length}
		</p>
		<Button onclick={() => go(-1)} disabled={at === 0}>Back</Button>
		<Button onclick={() => go(1)} variant="primary" disabled={at === last}>Next</Button>
		<a
			href={resolve('/(app)/advisory/business-reviews/[id]', { id: r.id })}
			class="text-sm text-fg-muted hover:text-fg"
		>
			Close
		</a>
	</header>
	<main class="mx-auto w-full max-w-5xl flex-1 overflow-y-auto px-8 py-10" aria-live="polite">
		<ReviewSections {sections} summary={r.summary} only={at} large />
	</main>
</div>
