<!--
	The Finish node's panel: what the workflow returns (`spec.outputs`), a
	name and a value (usually an expression) each. Callers read them as
	`steps.<id>.output.<name>`; a webhook answering after the run returns them.
-->
<script lang="ts">
	import { Flag, Plus, Trash2 } from '@lucide/svelte';
	import { Button } from '@usehuxley/ui';
	import { isStep } from './catalog.ts';
	import type { EditorContext } from './context.ts';
	import ExpressionInput from './ExpressionInput.svelte';
	import { outputsOf } from './outputs.ts';
	import { OUTPUTS_KEY } from './problems.ts';
	import SidePanel from './SidePanel.svelte';
	import { mcpOutputsFor } from './mcp.ts';
	import { andGraphqlOutputs } from './graphql.ts';
	import { namesFor } from './suggest.ts';

	let { editor }: { editor: EditorContext } = $props();

	let outputs = $derived(Object.entries(outputsOf(editor.document)));
	let problems = $derived(editor.problemsWithin(OUTPUTS_KEY));
	// Everything the workflow's steps make is readable by then.
	let names = $derived.by(() => {
		const spec = isStep(editor.document.spec) ? editor.document.spec : {};
		const steps = Array.isArray(spec.steps) ? spec.steps : [];
		return namesFor(
			editor.document,
			['spec', 'steps', steps.length],
			andGraphqlOutputs(mcpOutputsFor(editor.mcpLists), editor.orgId, editor.graphqlSchemas)
		);
	});
	let nameErrors = $state<Record<number, string>>({});

	const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

	/** Replaces the outputs, keeping their order. */
	function write(entries: [string, unknown][]) {
		const spec = editor.document.spec;
		if (!isStep(spec)) return;
		if (entries.length === 0) delete spec.outputs;
		else spec.outputs = Object.fromEntries(entries);
		editor.changed();
	}

	function rename(i: number, raw: string) {
		const name = raw.trim();
		if (!NAME.test(name)) {
			nameErrors[i] = 'Letters, digits and _, not starting with a digit';
			return;
		}
		if (outputs.some(([other], j) => j !== i && other === name)) {
			nameErrors[i] = 'Another output has this name';
			return;
		}
		delete nameErrors[i];
		write(outputs.map(([k, v], j) => (j === i ? [name, v] : [k, v])));
	}

	/** An expression or plain words stay text; JSON (a number, a list…) is parsed. */
	function setValue(i: number, raw: string) {
		const trimmed = raw.trim();
		let value: unknown = raw;
		if (!trimmed.startsWith('{{') && /^([[{"\d-]|true$|false$|null$)/.test(trimmed)) {
			try {
				value = JSON.parse(trimmed);
			} catch {
				value = raw;
			}
		}
		write(outputs.map(([k, v], j) => (j === i ? [k, value] : [k, v])));
	}

	function text(value: unknown): string {
		return typeof value === 'string' ? value : JSON.stringify(value, null, 2);
	}

	function add() {
		const taken = new Set(outputs.map(([k]) => k));
		let n = outputs.length + 1;
		while (taken.has(`output_${n}`)) n++;
		write([...outputs, [`output_${n}`, '{{ }}']]);
	}

	function remove(i: number) {
		nameErrors = {};
		write(outputs.filter((_, j) => j !== i));
	}
</script>

<SidePanel
	icon={Flag}
	kicker="Finish"
	title="What the Workflow Returns"
	description="Workflows that run this one read them as steps.<id>.output.<name>; a webhook that waits for the run answers with them."
	label="Outputs"
	onclose={() => editor.select(null)}
>
	{#if problems.length > 0}
		<ul class="rounded-control border border-warning/40 bg-warning/5 p-2 text-sm text-fg">
			{#each problems as problem, i (i)}<li>{problem}</li>{/each}
		</ul>
	{/if}
	<!-- Keyed by name: a renamed output's value editor is made again, so its
	     accessible name ("Output <name>") follows the rename. -->
	{#each outputs as [name, value], i (name)}
		<div
			class="flex flex-col gap-1.5 rounded-card border border-border p-3"
			role="group"
			aria-label="Output {i + 1}"
		>
			<div class="flex items-center gap-2">
				<label for="output-{i}-name" class="sr-only">Output {i + 1} name</label>
				<input
					id="output-{i}-name"
					class="min-w-0 flex-1 rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
					value={name}
					readonly={editor.readonly}
					autocomplete="off"
					onchange={(e) => rename(i, e.currentTarget.value)}
				/>
				{#if !editor.readonly}
					<button
						type="button"
						class="grid size-8 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
						aria-label="Remove output {name}"
						onclick={() => remove(i)}
					>
						<Trash2 size={15} />
					</button>
				{/if}
			</div>
			{#if nameErrors[i]}<p class="text-xs text-danger" role="alert">{nameErrors[i]}</p>{/if}
			<ExpressionInput
				id="output-{i}-value"
				label="Output {name}"
				value={text(value)}
				{names}
				readonly={editor.readonly}
				onchange={(v: string) => setValue(i, v)}
				preview={editor.preview}
			/>
		</div>
	{:else}
		<p class="text-sm text-fg-muted">No outputs: the run returns nothing.</p>
	{/each}
	{#if !editor.readonly}
		<div>
			<Button type="button" variant="secondary" size="sm" onclick={add}>
				<Plus size={15} /> Add Output
			</Button>
		</div>
	{/if}
</SidePanel>
