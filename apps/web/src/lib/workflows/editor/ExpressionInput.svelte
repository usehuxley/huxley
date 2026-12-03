<!--
	An expression field: the code editor in Jinja, compact. While typing
	inside `{{ }}` it completes what the step can read (inputs, earlier
	steps, loop items, run variables, filters and functions); problems the
	server finds in it are underlined as you type. Edits are committed
	shortly after typing stops, and when the field goes away.

	The expand button opens the same text in a large editor in a dialog,
	for longer templates; closing it commits.
-->
<script lang="ts">
	import { onDestroy, untrack } from 'svelte';
	import { Maximize2 } from '@lucide/svelte';
	import { Button, CodeEditor, Dialog, type CodeDiagnostic } from '@usehuxley/ui';
	import { complete, type Suggestion } from './suggest.ts';
	import type { PreviewResult } from './context.ts';
	import PreviewButton from './PreviewButton.svelte';

	let {
		id,
		label,
		value,
		names,
		readonly = false,
		onchange,
		preview,
		check,
		lines = 4
	}: {
		id: string;
		/** Its accessible name (the field's label). */
		label: string;
		value: string;
		names: Suggestion[];
		readonly?: boolean;
		onchange: (value: string) => void;
		/** Evaluates the expression against the latest run. */
		preview?: (expression: unknown) => Promise<PreviewResult>;
		/** The server's problems with this field, were it this text. */
		check?: (text: string) => Promise<string[]>;
		/** Height in lines before it scrolls. */
		lines?: number;
	} = $props();

	let text = $state(untrack(() => value));
	let committed = untrack(() => value);
	let timer: ReturnType<typeof setTimeout> | undefined;

	// A new value from outside (another step selected, undo) replaces ours.
	$effect(() => {
		const v = value;
		untrack(() => {
			if (v !== committed) {
				committed = v;
				text = v;
			}
		});
	});

	function commit() {
		clearTimeout(timer);
		if (text !== committed) {
			committed = text;
			onchange(text);
		}
	}
	function edited() {
		clearTimeout(timer);
		timer = setTimeout(commit, 400);
	}
	onDestroy(commit);

	let expanded = $state(false);
	// Closing the large editor commits what was typed there.
	$effect(() => {
		if (!expanded) untrack(commit);
	});

	const completions = (doc: string, pos: number) => {
		const found = complete(doc, pos, names);
		if (!found) return null;
		return {
			from: found.from,
			to: found.to,
			options: found.items.map((s) => ({ label: s.label, detail: s.detail }))
		};
	};

	const lint = $derived(
		check
			? async (doc: string): Promise<CodeDiagnostic[]> =>
					(await check(doc)).map((message) => ({
						from: 0,
						to: doc.length,
						severity: 'error' as const,
						message
					}))
			: undefined
	);
</script>

<div class="expression flex flex-col gap-1" {id}>
	<div class="relative">
		<CodeEditor
			{label}
			language="jinja"
			compact
			{lines}
			{readonly}
			complete={completions}
			{lint}
			onchange={edited}
			onblur={commit}
			bind:value={text}
		/>
		<button
			type="button"
			class="absolute top-1 right-1 z-10 rounded-control p-1 text-fg-muted hover:bg-surface-sunken hover:text-fg"
			aria-label="Expand {label}"
			title="Open in a larger editor"
			onclick={() => {
				commit();
				expanded = true;
			}}
		>
			<Maximize2 size={14} />
		</button>
	</div>
	{#if preview && text.includes('{{')}
		<PreviewButton {preview} value={() => text} />
	{/if}
</div>

<Dialog
	bind:open={expanded}
	size="wide"
	title={label}
	description={readonly
		? 'Read-only.'
		: 'Jinja: type inside {{ }} to complete inputs, steps, filters and functions.'}
>
	{#if expanded}
		<div class="flex flex-col gap-1">
			<CodeEditor
				label="{label} (expanded)"
				language="jinja"
				lines={28}
				{readonly}
				autofocus
				complete={completions}
				{lint}
				onchange={edited}
				bind:value={text}
			/>
			{#if preview && text.includes('{{')}
				<PreviewButton {preview} value={() => text} />
			{/if}
		</div>
	{/if}
	{#snippet footer()}
		<Button variant="primary" onclick={() => (expanded = false)}>Done</Button>
	{/snippet}
</Dialog>

<style>
	/* Room for the expand button at the end of the first line. */
	.expression :global(.code-editor[data-compact] .cm-content) {
		padding-right: 1.75rem;
	}
</style>
