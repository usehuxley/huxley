<script lang="ts">
	import { toneClasses } from './tags.ts';
	let {
		name,
		tone = 'neutral',
		onclick,
		title
	}: { name: string; tone?: string; onclick?: () => void; title?: string } = $props();
	let classes = $derived(
		`inline-flex h-5 items-center whitespace-nowrap rounded border px-1.5 text-[11.5px] font-semibold ${toneClasses(tone)}`
	);
</script>

{#if onclick}
	<button type="button" class="{classes} hover:border-current" {title} {onclick}>{name}</button>
{:else}
	<span class={classes}>{name}</span>
{/if}
