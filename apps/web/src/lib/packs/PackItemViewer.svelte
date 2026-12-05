<!--
	One item of a pack under review, read before installing: a workflow on
	the canvas (select a step to see its settings) and as YAML, a form as
	it'll be filled in and as JSON, and every other file as it is.
-->
<script lang="ts">
	import { CodeEditor, FormRenderer, Tabs } from '@usehuxley/ui';
	import type { CodeLanguage } from '@usehuxley/ui';
	import VisualEditor from '#lib/workflows/editor/VisualEditor.svelte';
	import { fromYaml } from '#lib/workflows/yaml.ts';

	type File = { path: string; language: string; text: string; truncated: boolean };
	let { kind, files }: { kind: string; files: File[] } = $props();

	const LANGUAGES: CodeLanguage[] = [
		'powershell',
		'python',
		'javascript',
		'yaml',
		'json',
		'markdown',
		'html',
		'text'
	];
	const language = (l: string): CodeLanguage =>
		LANGUAGES.includes(l as CodeLanguage) ? (l as CodeLanguage) : 'text';

	// A workflow's document, for the canvas.
	let workflow = $derived.by(() => {
		if (kind !== 'workflows' || !files[0]) return undefined;
		const parsed = fromYaml(files[0].text);
		return 'document' in parsed && parsed.document && typeof parsed.document === 'object'
			? (parsed.document as Record<string, unknown>)
			: undefined;
	});
	// A form's schema and hints, for the preview.
	let form = $derived.by(() => {
		if (kind !== 'forms' || !files[0]) return undefined;
		try {
			const file = JSON.parse(files[0].text) as { schema?: unknown; ui?: unknown };
			return { schema: file.schema, ui: file.ui ?? {} };
		} catch {
			return undefined;
		}
	});
	let values = $state<Record<string, unknown>>({});

	let tabs = $derived([
		...(workflow ? [{ value: 'canvas', label: 'Canvas' }] : []),
		...(form ? [{ value: 'preview', label: 'Preview' }] : []),
		...files.map((f) => ({ value: f.path, label: f.path.split('/').pop() ?? f.path }))
	]);
</script>

{#if files.length === 0}
	<p class="text-sm text-fg-muted">There's nothing to show for this item.</p>
{:else}
	<Tabs items={tabs} label="Item contents">
		{#snippet panel(which)}
			<div class="pt-3">
				{#if which === 'canvas' && workflow}
					<div
						class="flex h-[62vh] flex-col overflow-hidden rounded-card border border-border"
						aria-label="Workflow canvas preview"
					>
						<VisualEditor draft={workflow} diagnostics={[]} readonly {overview} />
					</div>
				{:else if which === 'preview' && form}
					<div class="max-w-xl">
						<FormRenderer schema={form.schema} ui={form.ui} bind:values idPrefix="pack-preview" />
					</div>
				{:else}
					{@const file = files.find((f) => f.path === which)}
					{#if file}
						<CodeEditor
							label={file.path}
							language={language(file.language)}
							value={file.text}
							lines={28}
							readonly
						/>
						{#if file.truncated}
							<p class="mt-2 text-xs text-fg-muted">Only the start of this file is shown.</p>
						{/if}
					{/if}
				{/if}
			</div>
		{/snippet}
	</Tabs>
{/if}

{#snippet overview()}
	<div>
		<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Read only</p>
		<h2 class="text-[17px] font-extrabold tracking-tight text-fg">As the pack has it</h2>
		<p class="mt-1 text-[13px] text-fg-muted">
			Select a step to see its settings, Start for what starts it (its triggers arrive switched off,
			but manual) or Finish for what it returns.
		</p>
	</div>
{/snippet}
