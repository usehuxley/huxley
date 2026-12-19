<!--
	The form designer: the form on a canvas, and a side panel for what's
	selected (a field's settings, the field picker after a +, or, with
	nothing selected, the page's `overview`: the form's settings).
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { FieldKind } from '@usehuxley/ui';
	import { newField, type BuilderField, type LookupAction } from '#lib/form-renderer/builder.ts';
	import FieldPanel from './FieldPanel.svelte';
	import FieldPicker from './FieldPicker.svelte';
	import FormCanvas from './FormCanvas.svelte';

	let {
		fields = $bindable([]),
		selected = $bindable(null),
		picking = $bindable(null),
		readonly = false,
		title,
		description,
		problems,
		schema,
		ui,
		optionsUrl,
		lookupActions = null,
		overview,
		preview = false,
		corner
	}: {
		fields?: BuilderField[];
		selected?: number | null;
		picking?: number | null;
		readonly?: boolean;
		title: string;
		description?: string | null;
		problems: Map<number, string>;
		schema: unknown;
		ui: unknown;
		optionsUrl?: (name: string) => string;
		/** The read-only actions choices can come from; `null`: not known. */
		lookupActions?: LookupAction[] | null;
		/** The side panel when nothing is selected. */
		overview: Snippet;
		/** Fill the form in instead of designing it. */
		preview?: boolean;
		/** Controls at the canvas's top right. */
		corner?: Snippet;
	} = $props();

	const labelOf = (f: BuilderField) => f.label.trim() || f.name;
	let where = $derived(
		picking === null
			? ''
			: picking === 0
				? fields.length
					? 'At the start of the form.'
					: 'The first field.'
				: picking >= fields.length
					? 'At the end of the form.'
					: `After ${labelOf(fields[picking - 1])}.`
	);

	function add(kind: FieldKind) {
		if (picking === null) return;
		const at = Math.min(picking, fields.length);
		fields.splice(
			at,
			0,
			newField(
				kind,
				fields.map((f) => f.name)
			)
		);
		picking = null;
		selected = at;
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key !== 'Escape' || (selected === null && picking === null)) return;
		// Not while typing in the panel: Escape there is the field's.
		const target = e.target as HTMLElement | null;
		if (target?.closest('input, textarea, select, [role="dialog"]')) return;
		selected = null;
		picking = null;
	}
	// A field removed elsewhere (or a shorter list after a save) can't stay selected.
	$effect(() => {
		if (selected !== null && selected >= fields.length) selected = null;
	});
</script>

<svelte:window {onkeydown} />

<div
	class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
>
	<div class="relative h-[62vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
		<FormCanvas
			bind:fields
			bind:selected
			bind:picking
			{readonly}
			{title}
			{description}
			{problems}
			{schema}
			{ui}
			{optionsUrl}
			{preview}
			{corner}
		/>
	</div>
	<aside
		class="flex min-h-0 flex-col border-t border-border bg-surface lg:border-t-0 lg:border-l"
		aria-label="Side panel"
	>
		{#if picking !== null && !readonly}
			<FieldPicker {where} onpick={add} oncancel={() => (picking = null)} />
		{:else if selected !== null && fields[selected]}
			{#key selected}
				<FieldPanel
					bind:fields
					index={selected}
					problem={problems.get(selected)}
					actions={lookupActions}
					{readonly}
					onclose={() => (selected = null)}
					onremove={() => {
						if (selected === null) return;
						fields.splice(selected, 1);
						selected = null;
					}}
				/>
			{/key}
		{:else}
			{@render overview()}
		{/if}
	</aside>
</div>
