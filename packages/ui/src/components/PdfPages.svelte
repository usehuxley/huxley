<!--
  A PDF's pages, one under the other, drawn with PDF.js (loaded only in the
  browser). Each page is a box the width of the container with the page's
  shape; `overlay` draws on top of it in fractions of the page as shown
  (origin top left), the same coordinates signing fields use.
-->
<script lang="ts" module>
	export interface PdfPageSize {
		width: number;
		height: number;
	}
</script>

<script lang="ts">
	import type { Snippet } from 'svelte';
	import { onDestroy, onMount } from 'svelte';

	let {
		src,
		pages = $bindable([]),
		overlay,
		label = 'Document',
		onerror
	}: {
		/** Where to fetch the PDF (same origin). */
		src: string;
		/** The pages' sizes in points, as shown; filled once the PDF loads. */
		pages?: PdfPageSize[];
		overlay?: Snippet<[number, PdfPageSize]>;
		label?: string;
		onerror?: (message: string) => void;
	} = $props();

	let canvases: HTMLCanvasElement[] = $state([]);
	let container: HTMLDivElement | undefined = $state();
	let loading = $state(true);
	let failed = $state('');
	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	let doc: any = null;
	let destroyed = false;
	let observer: IntersectionObserver | undefined;
	const drawn = new Set<number>();

	async function draw(index: number) {
		if (!doc || drawn.has(index) || destroyed) return;
		const canvas = canvases[index];
		if (!canvas || !container) return;
		drawn.add(index);
		const page = await doc.getPage(index + 1);
		const base = page.getViewport({ scale: 1 });
		const width = container.clientWidth || 800;
		const scale = (width / base.width) * Math.min(window.devicePixelRatio || 1, 2);
		const viewport = page.getViewport({ scale });
		canvas.width = Math.floor(viewport.width);
		canvas.height = Math.floor(viewport.height);
		await page.render({ canvas, viewport }).promise;
	}

	onMount(async () => {
		try {
			const pdfjs = await import('pdfjs-dist');
			const worker = await import('pdfjs-dist/build/pdf.worker.min.mjs?url');
			pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
			const res = await fetch(src, { credentials: 'same-origin' });
			if (!res.ok) throw new Error(`The document couldn't be loaded (${res.status}).`);
			const data = new Uint8Array(await res.arrayBuffer());
			doc = await pdfjs.getDocument({ data, useWasm: false, enableXfa: false }).promise;
			const sizes: PdfPageSize[] = [];
			for (let i = 1; i <= doc.numPages; i++) {
				const vp = (await doc.getPage(i)).getViewport({ scale: 1 });
				sizes.push({ width: vp.width, height: vp.height });
			}
			if (destroyed) return;
			pages = sizes;
			loading = false;
			await Promise.resolve();
			observer = new IntersectionObserver(
				(entries) => {
					for (const e of entries) {
						if (e.isIntersecting) void draw(Number((e.target as HTMLElement).dataset.page));
					}
				},
				{ rootMargin: '600px 0px' }
			);
			requestAnimationFrame(() => {
				for (const c of canvases) if (c) observer?.observe(c.parentElement ?? c);
			});
		} catch (e) {
			loading = false;
			failed = e instanceof Error ? e.message : 'The document couldn’t be shown.';
			onerror?.(failed);
		}
	});

	onDestroy(() => {
		destroyed = true;
		observer?.disconnect();
		void doc?.destroy?.();
	});
</script>

<div bind:this={container} class="flex w-full flex-col gap-4" aria-label={label}>
	{#if loading}
		<p class="py-10 text-center text-sm text-fg-muted" role="status">Loading the document…</p>
	{:else if failed}
		<p class="py-10 text-center text-sm text-danger" role="alert">{failed}</p>
	{/if}
	{#each pages as size, i (i)}
		<div
			class="relative w-full overflow-hidden rounded-card border border-border bg-white shadow-card"
			style:aspect-ratio="{size.width} / {size.height}"
			data-page={i}
			aria-label="Page {i + 1} of {pages.length}"
			role="group"
		>
			<canvas bind:this={canvases[i]} class="absolute inset-0 h-full w-full"></canvas>
			{#if overlay}{@render overlay(i, size)}{/if}
		</div>
	{/each}
</div>
