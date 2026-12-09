<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import type {
		CodeCompletion,
		CodeDiagnostic,
		CodeLanguage,
		JinjaScope
	} from './code-editor/types';
	import type { Controller } from './code-editor/setup';

	type Props = {
		value?: string;
		language?: CodeLanguage;
		/** Accessible name (required: there's no visible label inside). */
		label: string;
		/** Form field name: the text is submitted with the form. */
		name?: string;
		id?: string;
		readonly?: boolean;
		placeholder?: string;
		/** Height in lines before it scrolls. */
		lines?: number;
		/** Height in lines it starts at, even when shorter (default: a few). */
		minLines?: number;
		words?: CodeCompletion[];
		jinja?: JinjaScope;
		lint?: (text: string) => CodeDiagnostic[] | Promise<CodeDiagnostic[]>;
		/** Completes with the page's own logic (see `complete` in the setup). */
		complete?: (
			text: string,
			pos: number
		) => { from: number; to?: number; options: CodeCompletion[] } | null;
		/** One or a few lines with no gutters, e.g. an expression field. */
		compact?: boolean;
		/** Fills its container's height (which must have one), scrolling
		 * inside, instead of growing to `lines`. */
		fill?: boolean;
		/** Takes focus once it has loaded (e.g. opened in a dialog). */
		autofocus?: boolean;
		/** Called when the person edits it (not when the page sets the value). */
		onchange?: (value: string) => void;
		/** Called when the editor loses focus. */
		onblur?: () => void;
		class?: string;
	};
	let {
		value = $bindable(''),
		language = 'text',
		label,
		name,
		id,
		readonly = false,
		placeholder,
		lines = 16,
		minLines,
		words,
		jinja,
		lint,
		complete,
		compact = false,
		fill = false,
		autofocus = false,
		onchange,
		onblur,
		class: className = ''
	}: Props = $props();

	let host: HTMLDivElement;
	let field: HTMLInputElement | undefined = $state();

	/** The page's nonce for style elements (a meta tag the server fills in;
	 * an unfilled placeholder means there's none). */
	function styleNonce(): string | undefined {
		const value = document.querySelector<HTMLMetaElement>(
			'meta[name="huxley-style-nonce"]'
		)?.content;
		return value && !value.startsWith('%') ? value : undefined;
	}
	let editor: Controller | undefined = $state();

	onMount(() => {
		let cancelled = false;
		let made: Controller | undefined;
		// The editor arrives on demand; until then the text shows read-only.
		void import('./code-editor/setup').then(async ({ create }) => {
			if (cancelled) return;
			made = await create(host, {
				value: untrack(() => value),
				language: untrack(() => language),
				readonly: untrack(() => readonly),
				label,
				placeholder,
				words: words ? () => words ?? [] : undefined,
				jinja,
				lint,
				complete: complete ? (text, pos) => complete?.(text, pos) ?? null : undefined,
				compact,
				cspNonce: styleNonce(),
				onBlur: () => onblur?.(),
				onChange: (text, byPerson) => {
					value = text;
					if (byPerson) onchange?.(text);
				}
			});
			if (cancelled) {
				made.destroy();
				return;
			}
			// Set while it loaded (by the page): catch up.
			made.setValue(untrack(() => value));
			made.setReadonly(untrack(() => readonly));
			editor = made;
			if (untrack(() => autofocus)) made.focus();
		});
		// Submitting: the form gets the text as it is this instant, even typing
		// the editor hasn't read yet (capture: before SvelteKit reads the form).
		const form = host.closest('form');
		const beforeSubmit = () => {
			if (!made || cancelled) return;
			const text = made.flush();
			value = text;
			if (field) field.value = text;
		};
		form?.addEventListener('submit', beforeSubmit, { capture: true });
		return () => {
			cancelled = true;
			form?.removeEventListener('submit', beforeSubmit, { capture: true });
			made?.destroy();
		};
	});

	// Changes from outside (a reset, a loaded version) reach the editor.
	$effect(() => {
		const v = value;
		untrack(() => editor?.setValue(v));
	});
	$effect(() => {
		const r = readonly;
		untrack(() => editor?.setReadonly(r));
	});
</script>

<div
	class="code-editor {className}"
	style="--lines: {lines}{minLines ? `; --min-height: calc(${minLines} * 1.55em + 1rem)` : ''}"
	{id}
	data-language={language}
	data-compact={compact ? '' : undefined}
	data-fill={fill ? '' : undefined}
>
	<!-- The form's field, always: the editor writes it as you type. -->
	{#if name}<input type="hidden" {name} {value} bind:this={field} />{/if}
	{#if !editor}
		<!-- Until the editor loads: the text, read-only. Nothing editable is
		     swapped out from under someone typing (their keystrokes would be
		     lost with it). -->
		<pre
			aria-hidden="true"
			class="m-0 w-full overflow-hidden rounded-control border border-border-strong bg-surface p-3 font-mono text-xs whitespace-pre-wrap text-fg-muted"
			style="min-height: calc(min(var(--lines), 4) * 1.55em + 1.5rem)">{value ||
				placeholder ||
				''}</pre>
	{/if}
	<!-- Never display:none: CodeMirror measures itself (and decides whether
	     it's on screen, for its tooltips) as it's created. -->
	<div bind:this={host}></div>
</div>

<style>
	/* The scroller, not the editor, carries the height: the editor is a
	   flex column, so limiting it alone lets the gutters spill out. (No
	   overflow clipping on the editor: CodeMirror reads that as the cursor
	   being out of view and hides its tooltips.) */
	.code-editor :global(.cm-scroller) {
		max-height: calc(var(--lines) * 1.55em + 1rem);
		min-height: var(--min-height, 4.5em);
		overflow: auto;
	}
	.code-editor[data-compact] :global(.cm-scroller) {
		min-height: 0;
	}
	/* Filling a container: the editor takes its height and scrolls inside. */
	.code-editor[data-fill] {
		display: flex;
		height: 100%;
		flex-direction: column;
	}
	.code-editor[data-fill] > div:last-child {
		min-height: 0;
		flex: 1;
	}
	.code-editor[data-fill] :global(.cm-editor) {
		box-sizing: border-box;
		height: 100%;
	}
	.code-editor[data-fill] :global(.cm-scroller) {
		max-height: none;
	}
	.code-editor[data-compact] :global(.cm-content) {
		padding: 0.25rem 0.25rem;
	}
</style>
