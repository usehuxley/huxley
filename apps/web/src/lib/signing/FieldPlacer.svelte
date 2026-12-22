<!--
  Placing signing fields on a PDF: choose a signer and a kind of field,
  click the page to drop one, drag it to move, drag its corner to resize.
  Positions are fractions of the page as shown, from its top left.
-->
<script lang="ts">
	import { Trash2 } from '@lucide/svelte';
	import { Button, PdfPages, Select, Switch } from '@usehuxley/ui';
	import {
		FIELD_KINDS,
		PARTY_COLOURS,
		type FieldKind,
		type Party,
		type PlacedField
	} from './labels.ts';

	let {
		src,
		parties,
		fields = $bindable([]),
		readonly = false
	}: {
		src: string;
		parties: Party[];
		fields?: PlacedField[];
		readonly?: boolean;
	} = $props();
	const uid = $props.id();

	// svelte-ignore state_referenced_locally
	let party = $state(parties[0]?.key ?? '');
	let kind: FieldKind = $state('signature');
	let selected: number | null = $state(null);
	let drag: {
		index: number;
		mode: 'move' | 'resize';
		startX: number;
		startY: number;
		box: DOMRect;
		orig: PlacedField;
	} | null = null;

	$effect(() => {
		if (!parties.some((p) => p.key === party)) party = parties[0]?.key ?? '';
	});

	const colour = (key: string) =>
		PARTY_COLOURS[
			Math.max(
				0,
				parties.findIndex((p) => p.key === key)
			) % PARTY_COLOURS.length
		];
	const kindLabel = (k: string) => FIELD_KINDS.find((f) => f.value === k)?.label ?? k;
	const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

	function patch(change: Partial<PlacedField>) {
		if (selected === null) return;
		const f = fields[selected];
		if (f) fields[selected] = { ...f, ...change };
	}

	function place(e: MouseEvent, page: number) {
		if (readonly || !party) return;
		if ((e.target as HTMLElement).closest('[data-field]')) return;
		const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
		const spec = FIELD_KINDS.find((f) => f.value === kind)!;
		const x = clamp((e.clientX - box.left) / box.width - spec.width / 2, 0, 1 - spec.width);
		const y = clamp((e.clientY - box.top) / box.height - spec.height / 2, 0, 1 - spec.height);
		fields = [
			...fields,
			{
				party,
				kind,
				page: page + 1,
				x,
				y,
				width: spec.width,
				height: spec.height,
				required: kind !== 'checkbox',
				label: ''
			}
		];
		selected = fields.length - 1;
	}

	function start(e: PointerEvent, index: number, mode: 'move' | 'resize') {
		if (readonly) return;
		e.stopPropagation();
		e.preventDefault();
		selected = index;
		const pageEl = (e.currentTarget as HTMLElement).closest('[data-page]') as HTMLElement;
		drag = {
			index,
			mode,
			startX: e.clientX,
			startY: e.clientY,
			box: pageEl.getBoundingClientRect(),
			orig: { ...fields[index] }
		};
		window.addEventListener('pointermove', move);
		window.addEventListener('pointerup', end, { once: true });
	}

	function move(e: PointerEvent) {
		if (!drag) return;
		const dx = (e.clientX - drag.startX) / drag.box.width;
		const dy = (e.clientY - drag.startY) / drag.box.height;
		const o = drag.orig;
		const next = { ...o };
		if (drag.mode === 'move') {
			next.x = clamp(o.x + dx, 0, 1 - o.width);
			next.y = clamp(o.y + dy, 0, 1 - o.height);
		} else {
			next.width = clamp(o.width + dx, 0.02, 1 - o.x);
			next.height = clamp(o.height + dy, 0.015, 1 - o.y);
		}
		fields[drag.index] = next;
	}

	function end() {
		drag = null;
		window.removeEventListener('pointermove', move);
	}

	function remove(index: number) {
		fields = fields.filter((_, i) => i !== index);
		selected = null;
	}

	function keydown(e: KeyboardEvent, index: number) {
		if (readonly) return;
		if (e.key === 'Delete' || e.key === 'Backspace') {
			e.preventDefault();
			remove(index);
		}
	}

	let current = $derived(selected !== null ? fields[selected] : undefined);
</script>

<div class="grid gap-4 lg:grid-cols-[16rem_1fr]">
	<aside class="flex flex-col gap-4 lg:sticky lg:top-4 lg:self-start">
		{#if !readonly}
			<div class="flex flex-col gap-2">
				<p class="text-xs font-bold text-fg-subtle">Signer</p>
				{#if parties.length === 0}
					<p class="text-sm text-fg-muted">Add a signer first.</p>
				{:else}
					<div class="flex flex-col gap-1" role="radiogroup" aria-label="Signer">
						{#each parties as p (p.key)}
							<button
								type="button"
								role="radio"
								aria-checked={party === p.key}
								class="flex items-center gap-2 rounded-control px-2 py-1.5 text-left text-sm {party ===
								p.key
									? 'bg-surface-sunken font-semibold text-fg'
									: 'text-fg-muted hover:bg-surface-sunken'}"
								onclick={() => (party = p.key)}
							>
								<span class="h-3 w-3 shrink-0 rounded-full" style:background={colour(p.key)}></span>
								<span class="truncate">{p.name}</span>
							</button>
						{/each}
					</div>
				{/if}
			</div>
			<div class="flex flex-col gap-2">
				<p class="text-xs font-bold text-fg-subtle">Field</p>
				<div class="grid grid-cols-2 gap-1" role="radiogroup" aria-label="Field">
					{#each FIELD_KINDS as f (f.value)}
						<Button
							size="sm"
							variant={kind === f.value ? 'primary' : 'secondary'}
							role="radio"
							aria-checked={kind === f.value}
							onclick={() => (kind = f.value)}
						>
							{f.label}
						</Button>
					{/each}
				</div>
				<p class="text-xs text-fg-muted">Click the page to place it. Drag to move it.</p>
			</div>
		{/if}
		{#if current && selected !== null}
			<div class="flex flex-col gap-2 rounded-card border border-border p-3">
				<p class="text-sm font-semibold text-fg">{kindLabel(current.kind)}</p>
				{#if !readonly}
					<div class="flex flex-col gap-1 text-xs font-bold text-fg-subtle">
						<label for="{uid}-signer">Signer</label>
						<Select
							id="{uid}-signer"
							value={current.party}
							options={parties.map((p) => ({ value: p.key, label: p.name }))}
							onchange={(e: Event) =>
								patch({ party: (e.currentTarget as HTMLSelectElement).value })}
						/>
					</div>
					{#if current.kind === 'text' || current.kind === 'checkbox'}
						<label class="flex flex-col gap-1 text-xs font-bold text-fg-subtle">
							Label
							<input
								class="rounded-control border border-border bg-surface px-2 py-1 text-sm font-normal text-fg"
								value={current.label}
								maxlength={100}
								oninput={(e) => patch({ label: e.currentTarget.value })}
							/>
						</label>
					{/if}
					{#if current.kind !== 'date' && current.kind !== 'name'}
						<label class="flex items-center justify-between gap-2 text-sm text-fg">
							Required
							<Switch
								checked={current.required}
								onchange={(e: Event) =>
									patch({ required: (e.currentTarget as HTMLInputElement).checked })}
							/>
						</label>
					{/if}
					<Button size="sm" variant="ghost" onclick={() => remove(selected!)}>
						<Trash2 size={14} /> Remove Field
					</Button>
				{/if}
			</div>
		{/if}
		<p class="text-xs text-fg-muted">
			{fields.length}
			{fields.length === 1 ? 'field' : 'fields'}. Signers without a signature field get one at the
			end of the document.
		</p>
	</aside>

	<PdfPages {src} label="Document">
		{#snippet overlay(index: number)}
			<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
			<div
				class="absolute inset-0 {readonly ? '' : 'cursor-crosshair'}"
				data-page={index}
				onclick={(e) => place(e, index)}
			>
				{#each fields as f, i (i)}
					{#if f.page === index + 1}
						<div
							data-field
							role="button"
							tabindex="0"
							aria-label="{kindLabel(f.kind)} for {parties.find((p) => p.key === f.party)?.name ??
								'nobody'}"
							class="absolute flex touch-none items-center justify-center overflow-hidden rounded-sm text-[10px] font-semibold select-none {readonly
								? ''
								: 'cursor-move'}"
							style:left="{f.x * 100}%"
							style:top="{f.y * 100}%"
							style:width="{f.width * 100}%"
							style:height="{f.height * 100}%"
							style:background="color-mix(in srgb, {colour(f.party)} 18%, transparent)"
							style:outline="{selected === i ? 2 : 1}px solid {colour(f.party)}"
							style:color={colour(f.party)}
							onpointerdown={(e) => start(e, i, 'move')}
							onkeydown={(e) => keydown(e, i)}
							onfocus={() => (selected = i)}
						>
							<span class="truncate px-1">{f.label || kindLabel(f.kind)}</span>
							{#if !readonly}
								<span
									class="absolute right-0 bottom-0 h-2.5 w-2.5 cursor-se-resize"
									style:background={colour(f.party)}
									aria-hidden="true"
									onpointerdown={(e) => start(e, i, 'resize')}
								></span>
							{/if}
						</div>
					{/if}
				{/each}
			</div>
		{/snippet}
	</PdfPages>
</div>
