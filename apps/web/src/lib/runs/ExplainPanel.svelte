<script lang="ts">
	/** The AI's reading of why a run failed, once asked for (see explain.svelte.ts). */
	import { LoaderCircle, Sparkles, X } from '@lucide/svelte';
	import { Button } from '@usehuxley/ui';
	import { explanations } from './explain.svelte.ts';

	let { runId }: { runId: string } = $props();
	let asked = $derived(explanations.of(runId));
</script>

{#if asked?.open}
	<section
		class="rounded-card border border-accent/40 bg-accent-soft px-5 py-4"
		aria-label="AI explanation"
		aria-busy={asked.busy}
	>
		<header class="flex items-center gap-2">
			<Sparkles size={16} class="text-accent" />
			<h3 class="text-sm font-semibold text-fg">What the AI makes of it</h3>
			{#if asked.answer}
				<span class="rounded-full border border-border bg-surface px-2 text-[11px] text-fg-muted">
					{asked.answer.confidence} confidence
				</span>
			{/if}
			<button
				type="button"
				class="ml-auto rounded p-1 text-fg-muted hover:bg-surface hover:text-fg"
				aria-label="Close the explanation"
				onclick={() => explanations.close(runId)}
			>
				<X size={15} />
			</button>
		</header>
		{#if asked.busy}
			<p class="mt-3 flex items-center gap-2 text-sm text-fg-muted">
				<LoaderCircle size={15} class="animate-spin" /> Reading the run…
			</p>
		{:else if asked.failure}
			<p class="mt-3 text-sm text-danger" role="alert">{asked.failure}</p>
			<Button size="sm" class="mt-3" onclick={() => explanations.retry(runId)}>Try again</Button>
		{:else if asked.answer}
			<p class="mt-3 text-sm text-fg">{asked.answer.summary}</p>
			<p class="mt-3 text-xs font-semibold tracking-wide text-fg-subtle uppercase">Likely cause</p>
			<p class="mt-1 text-sm text-fg">{asked.answer.cause}</p>
			{#if asked.answer.fixes.length > 0}
				<p class="mt-3 text-xs font-semibold tracking-wide text-fg-subtle uppercase">What to do</p>
				<ol class="mt-1 list-decimal space-y-1 pl-5 text-sm text-fg">
					{#each asked.answer.fixes as fix, i (i)}<li>{fix}</li>{/each}
				</ol>
			{/if}
			<p class="mt-3 text-[11px] text-fg-subtle">
				{asked.answer.model} · AI can be wrong: check before changing the workflow.
			</p>
		{/if}
	</section>
{/if}
