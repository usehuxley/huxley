<script lang="ts">
	import type { Snippet } from 'svelte';

	/** A small rounded label in a list's cells, e.g. "Draft v3" or "Archived". */
	let {
		tone = 'neutral',
		title,
		children
	}: {
		tone?: 'neutral' | 'warning' | 'success' | 'info' | 'danger';
		title?: string;
		children: Snippet;
	} = $props();
	const TONES = {
		neutral: 'bg-surface-sunken text-fg-muted',
		warning: 'bg-warning-soft text-warning',
		success: 'bg-success-soft text-success',
		info: 'bg-info-soft text-info',
		danger: 'bg-danger-soft text-danger'
	};
</script>

<span
	class="inline-flex h-5 items-center rounded-full px-[7px] text-[11.5px] font-semibold whitespace-nowrap {TONES[
		tone
	]}"
	{title}
>
	{@render children()}
</span>
