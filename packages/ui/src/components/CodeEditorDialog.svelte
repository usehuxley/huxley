<!--
	A code editor opened large in a dialog (an "expand" button's target).
	It is always the one standard size, near the whole screen, with the
	editor filling it — not sized by the field it was opened from — so
	callers pass no sizes. `after` renders under the editor (e.g. a
	preview); Done closes it.
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import Button from './Button.svelte';
	import CodeEditor from './CodeEditor.svelte';
	import Dialog from './Dialog.svelte';
	import type { CodeCompletion, CodeDiagnostic, CodeLanguage } from './code-editor/types';

	type Props = {
		open?: boolean;
		title: string;
		description?: string;
		value?: string;
		language?: CodeLanguage;
		/** The editor's accessible name. */
		label: string;
		readonly?: boolean;
		lint?: (text: string) => CodeDiagnostic[] | Promise<CodeDiagnostic[]>;
		complete?: (
			text: string,
			pos: number
		) => { from: number; to?: number; options: CodeCompletion[] } | null;
		onchange?: (value: string) => void;
		/** Shown under the editor. */
		after?: Snippet;
	};

	let {
		open = $bindable(false),
		title,
		description,
		value = $bindable(''),
		language = 'text',
		label,
		readonly = false,
		lint,
		complete,
		onchange,
		after
	}: Props = $props();
</script>

<Dialog bind:open size="editor" {title} {description}>
	{#if open}
		<div class="min-h-0 flex-1">
			<CodeEditor
				{label}
				{language}
				fill
				{readonly}
				autofocus
				{complete}
				{lint}
				{onchange}
				bind:value
			/>
		</div>
		{@render after?.()}
	{/if}
	{#snippet footer()}
		<Button variant="primary" onclick={() => (open = false)}>Done</Button>
	{/snippet}
</Dialog>
