<!--
	A list of a page's sections to arrange: drag a row (or use its up and down
	buttons) to move it, hide it, and add hidden ones back from the list under
	it. A locked row (always shown) stays put; others can move past it.
	Dragging works like the report designer's block list.
-->
<script lang="ts">
	import { ArrowDown, ArrowUp, EyeOff, GripVertical, Lock, Plus } from '@lucide/svelte';
	import { moveBefore, swap, toggled, type SectionInfo } from '#lib/tickets/layout.ts';

	let {
		label,
		sections,
		order,
		hidden,
		onchange
	}: {
		/** The list's name, e.g. Side Panel. */
		label: string;
		sections: readonly SectionInfo[];
		/** Every section's id, in order (hidden ones keep their place). */
		order: string[];
		hidden: string[];
		onchange: (order: string[], hidden: string[]) => void;
	} = $props();

	let info = $derived(new Map(sections.map((s) => [s.id, s])));
	let shown = $derived(order.filter((id) => !hidden.includes(id) && info.has(id)));
	let away = $derived(order.filter((id) => hidden.includes(id) && info.has(id)));

	let dragging = $state<string | null>(null);
	/** Where a drop would land: before this shown index (shown.length: the end). */
	let dropGap = $state<number | null>(null);
	let noop = $derived.by(() => {
		if (dragging === null || dropGap === null) return true;
		const i = shown.indexOf(dragging);
		return dropGap === i || dropGap === i + 1;
	});

	function over(e: DragEvent, i: number) {
		if (dragging === null) return;
		e.preventDefault();
		const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
		dropGap = e.clientY < box.top + box.height / 2 ? i : i + 1;
	}
	function drop(e: DragEvent) {
		e.preventDefault();
		if (dragging !== null && dropGap !== null && !noop) {
			onchange(moveBefore(order, dragging, shown[dropGap] ?? null), hidden);
		}
		dragging = null;
		dropGap = null;
	}
	const tool =
		'grid size-7 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent';
</script>

<div class="flex flex-col gap-2">
	<h3 class="text-sm font-semibold text-fg">{label}</h3>
	<ol class="flex flex-col gap-1.5" aria-label={label}>
		{#each shown as id, i (id)}
			{@const s = info.get(id)}
			{#if s}
				<li
					class="relative flex items-center gap-2 rounded-control border border-border bg-surface px-2 py-1.5 {dragging ===
					id
						? 'opacity-40'
						: ''}"
					draggable={!s.locked}
					data-section={id}
					ondragstart={(e) => {
						dragging = id;
						e.dataTransfer?.setData('text/plain', id);
						if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
					}}
					ondragover={(e) => over(e, i)}
					ondrop={drop}
					ondragend={() => {
						dragging = null;
						dropGap = null;
					}}
				>
					{#if !noop && dropGap === i}
						<span class="absolute -top-[4px] right-2 left-2 h-[3px] rounded bg-accent"></span>
					{/if}
					{#if !noop && dropGap === i + 1 && i === shown.length - 1}
						<span class="absolute right-2 -bottom-[4px] left-2 h-[3px] rounded bg-accent"></span>
					{/if}
					<span
						class="shrink-0 text-fg-subtle {s.locked ? '' : 'cursor-grab'}"
						aria-hidden="true"
						title={s.locked ? 'Always shown' : 'Drag to move'}
					>
						{#if s.locked}<Lock size={14} />{:else}<GripVertical size={16} />{/if}
					</span>
					<span class="min-w-0 flex-1">
						<span class="block text-sm text-fg">{s.label}</span>
						{#if s.locked}
							<span class="block text-xs text-fg-muted">Always shown</span>
						{:else if s.hint}
							<span class="block truncate text-xs text-fg-muted">{s.hint}</span>
						{/if}
					</span>
					{#if !s.locked}
						<button
							type="button"
							class={tool}
							aria-label="Move {s.label} Up"
							title="Move Up"
							disabled={i === 0}
							onclick={() => onchange(swap(order, id, shown[i - 1]), hidden)}
						>
							<ArrowUp size={14} />
						</button>
						<button
							type="button"
							class={tool}
							aria-label="Move {s.label} Down"
							title="Move Down"
							disabled={i === shown.length - 1}
							onclick={() => onchange(swap(order, id, shown[i + 1]), hidden)}
						>
							<ArrowDown size={14} />
						</button>
						<button
							type="button"
							class={tool}
							aria-label="Hide {s.label}"
							title="Hide"
							onclick={() => onchange(order, toggled(hidden, id, true))}
						>
							<EyeOff size={14} />
						</button>
					{/if}
				</li>
			{/if}
		{/each}
	</ol>
	{#if away.length > 0}
		<div class="flex flex-col gap-1.5">
			<p class="text-xs font-medium text-fg-muted">Hidden</p>
			<ul class="flex flex-col gap-1.5" aria-label="Hidden from {label}">
				{#each away as id (id)}
					{@const s = info.get(id)}
					{#if s}
						<li
							class="flex items-center gap-2 rounded-control border border-dashed border-border px-2 py-1.5"
						>
							<span class="min-w-0 flex-1 text-sm text-fg-muted">{s.label}</span>
							<button
								type="button"
								class="flex items-center gap-1 rounded-control px-2 py-1 text-xs font-medium text-accent hover:bg-surface-sunken"
								aria-label="Add Back {s.label}"
								onclick={() => onchange(order, toggled(hidden, id, false))}
							>
								<Plus size={13} /> Add Back
							</button>
						</li>
					{/if}
				{/each}
			</ul>
		</div>
	{/if}
</div>
