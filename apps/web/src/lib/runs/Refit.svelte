<script lang="ts">
	/** Fits the view again when the canvas changes size (inside SvelteFlow). */
	import { useSvelteFlow, type FitViewOptions } from '@xyflow/svelte';
	import { untrack } from 'svelte';

	let { size, options }: { size: unknown; options: FitViewOptions } = $props();
	const { fitView } = useSvelteFlow();
	let first = true;
	$effect(() => {
		void size;
		if (first) {
			first = false;
			return;
		}
		// After the new height is laid out.
		requestAnimationFrame(() => void fitView(untrack(() => options)));
	});
</script>
