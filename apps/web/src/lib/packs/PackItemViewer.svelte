<!--
	One item of a pack under review, read before installing: a workflow on
	the canvas (select a step to see its settings) and as YAML, a form as
	it'll be filled in and as YAML, and every other file as it is.
-->
<script lang="ts">
	import { CodeEditor, FormRenderer, Tabs } from '@usehuxley/ui';
	import type { CodeLanguage } from '@usehuxley/ui';
	import VisualEditor from '#lib/workflows/editor/VisualEditor.svelte';
	import InterfaceChanges from '#lib/workflows/InterfaceChanges.svelte';
	import type { components } from '@usehuxley/api-client';
	import FileDiff from './FileDiff.svelte';
	import { fromYaml } from '#lib/workflows/yaml.ts';

	type File = { path: string; language: string; text: string; truncated: boolean };
	type Change = components['schemas']['FileChange'];
	let {
		kind,
		files,
		changes = [],
		workflowImpact = null,
		integrationImpact = null
	}: {
		kind: string;
		files: File[];
		/** For an update: what would change, file by file. */
		changes?: Change[];
		workflowImpact?: components['schemas']['Impact'] | null;
		integrationImpact?: components['schemas']['UpdatePreview'] | null;
	} = $props();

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
	// A form's schema and hints, for the preview (`spec` of its document).
	let form = $derived.by(() => {
		if (kind !== 'forms' || !files[0]) return undefined;
		const parsed = fromYaml(files[0].text);
		const doc = 'document' in parsed ? (parsed.document as { spec?: unknown }) : undefined;
		const spec =
			doc && typeof doc.spec === 'object' && doc.spec
				? (doc.spec as { schema?: unknown; ui?: unknown })
				: undefined;
		return spec?.schema ? { schema: spec.schema, ui: spec.ui ?? {} } : undefined;
	});
	let values = $state<Record<string, unknown>>({});

	let hasImpact = $derived(
		!!workflowImpact && (workflowImpact.changes.length > 0 || workflowImpact.callers.length > 0)
	);
	let tabs = $derived([
		...(changes.length > 0 || hasImpact || integrationImpact
			? [{ value: 'changes', label: `What Changes (${changes.length})` }]
			: []),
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
				{#if which === 'changes'}
					<div class="flex flex-col gap-5">
						{#if workflowImpact && hasImpact}
							<section class="flex flex-col gap-2" aria-label="What it changes for its callers">
								<h3 class="text-sm font-semibold text-fg">
									Inputs and outputs{workflowImpact.breaking ? ': breaking' : ''}
								</h3>
								{#if workflowImpact.changes.length > 0}
									<InterfaceChanges changes={workflowImpact.changes} />
								{:else}
									<p class="text-sm text-fg-muted">The same as version {workflowImpact.against}.</p>
								{/if}
								{#if workflowImpact.callers.length > 0}
									<p class="text-sm font-medium text-fg">Workflows that call this one</p>
									<ul class="flex flex-col gap-1 text-sm" aria-label="Callers">
										{#each workflowImpact.callers as caller (caller.workflowId)}
											<li>
												{caller.name}
												<span class="text-fg-muted">
													· {caller.orgName} · version {caller.version}
												</span>
												{#each caller.problems as problem (problem)}
													<p class="ml-4 text-danger">{problem.replaceAll('`', '')}</p>
												{:else}
													<p class="ml-4 text-xs text-fg-muted">Nothing found that breaks.</p>
												{/each}
											</li>
										{/each}
									</ul>
								{/if}
							</section>
						{/if}
						{#if integrationImpact}
							{@const d = integrationImpact.diff}
							<section class="flex flex-col gap-1 text-sm" aria-label="What the new spec changes">
								<h3 class="font-semibold text-fg">
									Actions{d.breaking ? ': breaking' : ''}
								</h3>
								{#if d.added.length}<p>Added: {d.added.join(', ')}</p>{/if}
								{#if d.removed.length}<p class="text-danger">
										Removed: {d.removed.join(', ')}
									</p>{/if}
								{#if d.renamed.length}
									<p>Renamed: {d.renamed.map((r) => `${r.from} → ${r.to}`).join(', ')}</p>
								{/if}
								{#if d.changed.length}<p>Changed: {d.changed.map((c) => c.key).join(', ')}</p>{/if}
								{#if integrationImpact.affected.length}
									<p class="mt-1 font-medium text-danger">Published workflows it would break</p>
									<ul class="ml-4 list-disc" aria-label="Affected workflows">
										{#each integrationImpact.affected as w (w.workflowId)}
											<li>
												{w.name}:
												{w.steps
													.map((step) => `${step.stepId} (${step.action}): ${step.problem}`)
													.join('; ')}
											</li>
										{/each}
									</ul>
								{/if}
							</section>
						{/if}
						{#each changes as change (change.path)}
							<FileDiff installed={change.installed} pack={change.pack} path={change.path} />
						{:else}
							<p class="text-sm text-fg-muted">Its files are the same as what's installed.</p>
						{/each}
					</div>
				{:else if which === 'canvas' && workflow}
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
		<h2 class="text-[17px] font-extrabold tracking-tight text-fg">As the Pack Has It</h2>
		<p class="mt-1 text-[13px] text-fg-muted">
			Select a step to see its settings, Start for what starts it (its triggers arrive switched off,
			but manual) or Finish for what it returns.
		</p>
	</div>
{/snippet}
