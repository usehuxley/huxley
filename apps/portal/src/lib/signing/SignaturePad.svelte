<!--
  Adopting a signature or initials: drawn with a pointer, or typed and
  drawn in a handwriting style. Either way the result is a PNG data URL.
-->
<script lang="ts">
	import { untrack } from 'svelte';
	import { Button, Input } from '@usehuxley/ui';

	let {
		name,
		initials = false,
		onadopt,
		oncancel
	}: {
		/** The signer's name, for typing. */
		name: string;
		initials?: boolean;
		onadopt: (png: string, kind: 'drawn' | 'typed') => void;
		oncancel: () => void;
	} = $props();

	// Fixed for the pad's life: it's made afresh for each field kind.
	const WIDTH = untrack(() => (initials ? 300 : 600));
	const HEIGHT = 180;
	const INK = '#14194d';
	const HAND = '"Segoe Script", "Bradley Hand", "Brush Script MT", "Snell Roundhand", cursive';

	let mode: 'draw' | 'type' = $state('draw');
	let typed = $state(
		untrack(() =>
			initials
				? name
						.split(/\s+/)
						.filter(Boolean)
						.map((w) => w[0]?.toUpperCase())
						.join('')
				: name
		)
	);
	let canvas: HTMLCanvasElement | undefined = $state();
	let drawing = false;
	let strokes = $state(0);
	let last: { x: number; y: number } | null = null;

	function context() {
		const ctx = canvas?.getContext('2d');
		if (!ctx) return null;
		ctx.lineWidth = 3;
		ctx.lineCap = 'round';
		ctx.lineJoin = 'round';
		ctx.strokeStyle = INK;
		ctx.fillStyle = INK;
		return ctx;
	}

	function point(e: PointerEvent) {
		const r = canvas!.getBoundingClientRect();
		return {
			x: ((e.clientX - r.left) / r.width) * WIDTH,
			y: ((e.clientY - r.top) / r.height) * HEIGHT
		};
	}

	function down(e: PointerEvent) {
		if (!canvas) return;
		canvas.setPointerCapture(e.pointerId);
		drawing = true;
		last = point(e);
		const ctx = context();
		ctx?.beginPath();
		ctx?.arc(last.x, last.y, 1.5, 0, Math.PI * 2);
		ctx?.fill();
		strokes++;
	}

	function move(e: PointerEvent) {
		if (!drawing || !last) return;
		const p = point(e);
		const ctx = context();
		if (!ctx) return;
		ctx.beginPath();
		ctx.moveTo(last.x, last.y);
		ctx.lineTo(p.x, p.y);
		ctx.stroke();
		last = p;
	}

	function up() {
		drawing = false;
		last = null;
	}

	function clear() {
		context()?.clearRect(0, 0, WIDTH, HEIGHT);
		strokes = 0;
	}

	/** The typed text drawn as large as fits. */
	function typedPng(): string {
		const c = document.createElement('canvas');
		c.width = WIDTH;
		c.height = HEIGHT;
		const ctx = c.getContext('2d')!;
		ctx.fillStyle = INK;
		ctx.textBaseline = 'middle';
		ctx.textAlign = 'center';
		let size = 72;
		do {
			ctx.font = `${size}px ${HAND}`;
			size -= 4;
		} while (ctx.measureText(typed).width > WIDTH - 24 && size > 16);
		ctx.fillText(typed.trim(), WIDTH / 2, HEIGHT / 2);
		return c.toDataURL('image/png');
	}

	let ready = $derived(mode === 'draw' ? strokes > 0 : typed.trim().length > 0);

	function adopt() {
		if (!ready) return;
		if (mode === 'type') onadopt(typedPng(), 'typed');
		else if (canvas) onadopt(canvas.toDataURL('image/png'), 'drawn');
	}
</script>

<div class="flex flex-col gap-3">
	<div class="flex gap-2" role="tablist" aria-label="How to sign">
		<Button
			size="sm"
			variant={mode === 'draw' ? 'primary' : 'secondary'}
			role="tab"
			aria-selected={mode === 'draw'}
			onclick={() => (mode = 'draw')}
		>
			Draw
		</Button>
		<Button
			size="sm"
			variant={mode === 'type' ? 'primary' : 'secondary'}
			role="tab"
			aria-selected={mode === 'type'}
			onclick={() => (mode = 'type')}
		>
			Type
		</Button>
	</div>
	{#if mode === 'draw'}
		<canvas
			bind:this={canvas}
			width={WIDTH}
			height={HEIGHT}
			class="w-full touch-none rounded-card border border-dashed border-border-strong bg-white"
			style:aspect-ratio="{WIDTH} / {HEIGHT}"
			aria-label={initials ? 'Draw your initials here' : 'Draw your signature here'}
			onpointerdown={down}
			onpointermove={move}
			onpointerup={up}
			onpointercancel={up}
		></canvas>
		<div class="flex justify-end">
			<Button size="sm" variant="ghost" onclick={clear} disabled={strokes === 0}>Clear</Button>
		</div>
	{:else}
		<Input
			bind:value={typed}
			aria-label={initials ? 'Your initials' : 'Your name'}
			maxlength={initials ? 8 : 80}
		/>
		<div
			class="flex items-center justify-center rounded-card border border-border bg-white px-4 text-4xl"
			style:height="120px"
			style:font-family={HAND}
			style:color={INK}
		>
			{typed}
		</div>
	{/if}
	<p class="text-xs text-fg-muted">
		By selecting Adopt, you agree this is your electronic {initials ? 'initials' : 'signature'} and has
		the same effect as signing on paper.
	</p>
	<div class="flex justify-end gap-2">
		<Button variant="secondary" onclick={oncancel}>Cancel</Button>
		<Button onclick={adopt} disabled={!ready}>Adopt</Button>
	</div>
</div>
