<script lang="ts">
	/** A version number, e.g. "v3", in the lists' monospace tag. */
	let { version }: { version: number } = $props();
</script>

<span class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs font-semibold text-fg">
	v{version}
</span>
