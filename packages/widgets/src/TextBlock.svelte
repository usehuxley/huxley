<!--
	A text cell on a grid: a heading and plain paragraphs (blank lines
	between them), as written.
-->
<script lang="ts">
	let { heading = null, body = null }: { heading?: string | null; body?: string | null } = $props();
	let paragraphs = $derived(
		(body ?? '')
			.split(/\n\s*\n/)
			.map((p) => p.trim())
			.filter(Boolean)
	);
</script>

<section
	class="flex h-full min-h-0 flex-col gap-1.5 overflow-auto py-1"
	aria-label={heading ?? 'Text'}
>
	{#if heading}<h2 class="text-lg font-semibold text-fg">{heading}</h2>{/if}
	{#each paragraphs as p, i (i)}
		<p class="text-sm whitespace-pre-line text-fg-muted">{p}</p>
	{/each}
</section>
