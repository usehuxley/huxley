<script lang="ts">
	import { useSvelteFlow } from '@xyflow/svelte';

	/**
	 * Double-click the empty canvas to zoom in around the pointer; with Shift,
	 * to zoom out. Steps, edges, their "+" and the canvas's panels keep their
	 * own double-click (SvelteFlow's built-in zoom would fire on them too).
	 */
	let {
		container,
		minZoom,
		maxZoom
	}: {
		container: HTMLElement | undefined;
		minZoom: number;
		maxZoom: number;
	} = $props();

	const flow = useSvelteFlow();
	const STEP = 1.6;
	/** What a double-click there means already, or isn't the canvas. */
	const OWN =
		'.svelte-flow__node, .svelte-flow__edge, .svelte-flow__edgelabel-renderer, .svelte-flow__panel, .svelte-flow__controls, .svelte-flow__minimap, button, a, input, textarea, select, [contenteditable]';

	$effect(() => {
		if (!container) return;
		const element = container;
		const ondblclick = (event: MouseEvent) => {
			const target = event.target as Element | null;
			if (!target?.closest('.svelte-flow__pane') || target.closest(OWN)) return;
			event.preventDefault();
			const { x, y, zoom } = flow.getViewport();
			const next = Math.min(maxZoom, Math.max(minZoom, event.shiftKey ? zoom / STEP : zoom * STEP));
			if (next === zoom) return;
			// The point under the pointer stays put.
			const box = element.getBoundingClientRect();
			const px = event.clientX - box.left;
			const py = event.clientY - box.top;
			const scale = next / zoom;
			void flow.setViewport(
				{ x: px - (px - x) * scale, y: py - (py - y) * scale, zoom: next },
				{ duration: 200 }
			);
		};
		element.addEventListener('dblclick', ondblclick);
		return () => element.removeEventListener('dblclick', ondblclick);
	});
</script>
