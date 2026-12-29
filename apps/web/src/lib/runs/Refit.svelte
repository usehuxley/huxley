<script lang="ts">
	/**
	 * Fits the view to `boxes` whenever the canvas's measured size changes
	 * (Taller / Smaller, a window resize), or `key` does (say, a new set of
	 * nodes), inside SvelteFlow. It works from
	 * the size measured here rather than calling fitView, which can still
	 * see the old size right after a change.
	 */
	import { useSvelteFlow } from '@xyflow/svelte';
	import { untrack } from 'svelte';

	export interface Box {
		x: number;
		y: number;
		width: number;
		height: number;
	}

	let {
		width,
		height,
		boxes,
		minZoom,
		maxZoom = 1,
		padding = 32,
		key = ''
	}: {
		width: number;
		height: number;
		boxes: Box[];
		minZoom: number;
		maxZoom?: number;
		padding?: number;
		key?: string;
	} = $props();

	const flow = useSvelteFlow();
	let fitted: string | null = null;
	$effect(() => {
		const size = `${width}x${height} ${key}`;
		if (width <= 0 || height <= 0 || size === fitted) return;
		fitted = size;
		const targets = untrack(() => boxes);
		if (targets.length === 0) return;
		const left = Math.min(...targets.map((b) => b.x));
		const top = Math.min(...targets.map((b) => b.y));
		const right = Math.max(...targets.map((b) => b.x + b.width));
		const bottom = Math.max(...targets.map((b) => b.y + b.height));
		const zoom = Math.min(
			maxZoom,
			Math.max(
				minZoom,
				Math.min(
					(width - padding * 2) / Math.max(1, right - left),
					(height - padding * 2) / Math.max(1, bottom - top)
				)
			)
		);
		void flow.setViewport({
			x: width / 2 - ((left + right) / 2) * zoom,
			y: height / 2 - ((top + bottom) / 2) * zoom,
			zoom
		});
	});
</script>
