<script lang="ts">
	import { platformName } from '#lib/platform.ts';

	/** The tab title: `title · {platform name}`, or just the name. */
	let { title = '' }: { title?: string } = $props();
	let name = $derived(platformName());
</script>

<svelte:head>
	<title>{title ? `${title} · ${name}` : name}</title>
</svelte:head>
