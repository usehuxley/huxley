<!--
	Which AI provider and model an AI step uses (ADR-140): the workflow
	default (the ai_model variable), one chosen here (an AI provider
	integration, optionally a connection, and a model), or an AI model
	variable such as {{ vars.ai_fast }}.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import ModelPicker from '#lib/ai/ModelPicker.svelte';
	import type { AiChoice, AiProvider } from '#lib/ai/choice.ts';
	import { getField, type Step } from './catalog.ts';
	import type { EditorContext } from './context.ts';

	let {
		editor,
		step,
		set
	}: {
		editor: EditorContext;
		step: Step;
		set: (field: string, value: unknown) => void;
	} = $props();

	type Mode = 'default' | 'here' | 'variable';
	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	let integration = $derived(text(getField(step, 'with.integration')));
	let connection = $derived(text(getField(step, 'with.connection')));
	let model = $derived(text(getField(step, 'with.model')));
	// Choose Here shows its pickers before a provider is picked.
	let choosing = $state(false);
	let mode: Mode = $derived(
		integration || choosing ? 'here' : model.includes('{{') ? 'variable' : 'default'
	);
	let id = $derived(`ai-${text(step.id) || 'step'}`);

	let providers: AiProvider[] = $state([]);
	let loadedFor = $state('');
	$effect(() => {
		const orgId = editor.orgId;
		if (!orgId || loadedFor === orgId) return;
		loadedFor = orgId;
		void fetch(`${resolve('/(app)/ai/providers')}?${new URLSearchParams({ orgId, use: 'chat' })}`)
			.then((r) => (r.ok ? r.json() : []))
			.then((list: AiProvider[]) => (providers = list));
	});

	function choose(next: Mode) {
		if (next === mode) return;
		choosing = next === 'here';
		set('with.integration', next === 'here' ? (providers[0]?.key ?? undefined) : undefined);
		set('with.connection', undefined);
		set('with.model', next === 'variable' ? '{{ vars.ai_model }}' : undefined);
	}
	function pick(choice: AiChoice | null) {
		set('with.integration', choice?.integration || undefined);
		set('with.connection', choice?.connection || undefined);
		set('with.model', choice?.model || undefined);
	}
	const MODES: { value: Mode; label: string }[] = [
		{ value: 'default', label: 'Workflow Default' },
		{ value: 'here', label: 'Choose Here' },
		{ value: 'variable', label: 'From a Variable' }
	];
</script>

<fieldset class="flex flex-col gap-2" data-testid="ai-model-fields">
	<legend class="text-sm font-medium text-fg">AI Model</legend>
	<div class="flex flex-wrap gap-1" role="radiogroup" aria-label="Where the AI model comes from">
		{#each MODES as m (m.value)}
			<label
				class="cursor-pointer rounded-control border px-2 py-1 text-xs {mode === m.value
					? 'border-accent bg-accent-soft text-fg'
					: 'border-border text-fg-muted'}"
			>
				<input
					type="radio"
					class="sr-only"
					name="{id}-mode"
					value={m.value}
					checked={mode === m.value}
					disabled={editor.readonly}
					onchange={() => choose(m.value)}
				/>
				{m.label}
			</label>
		{/each}
	</div>
	{#if mode === 'default'}
		<p class="text-xs text-fg-muted">
			The ai_model variable: change it in
			<a class="text-accent hover:underline" href={resolve('/(app)/settings/ai')}>Settings → AI</a>
			to move every workflow that uses it at once.
		</p>
		<label for="{id}-override" class="text-xs text-fg-muted">Another model (optional)</label>
		<input
			id="{id}-override"
			class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
			value={model}
			placeholder="The default's model"
			disabled={editor.readonly}
			onchange={(e) => set('with.model', e.currentTarget.value.trim() || undefined)}
		/>
	{:else if mode === 'here'}
		{#if editor.orgId}
			<ModelPicker
				value={{ integration, connection: connection || null, model: model || null }}
				{providers}
				orgId={editor.orgId}
				id="{id}-choice"
				canRefresh={!editor.readonly}
				onchange={pick}
			/>
		{:else}
			<p class="text-xs text-fg-muted">Integration: {integration}{model ? ` · ${model}` : ''}</p>
		{/if}
		{#if providers.length === 0 && loadedFor}
			<p class="text-xs text-fg-muted">
				No AI providers here yet: add one in
				<a class="text-accent hover:underline" href={resolve('/(app)/integrations')}>
					Integrations
				</a>.
			</p>
		{/if}
	{:else}
		<label for="{id}-variable" class="text-xs text-fg-muted">An AI model variable</label>
		<input
			id="{id}-variable"
			class="rounded-control border border-border bg-surface px-2 py-1 font-mono text-sm text-fg"
			value={model}
			placeholder={'{{ vars.ai_fast }}'}
			disabled={editor.readonly}
			onchange={(e) => set('with.model', e.currentTarget.value.trim() || undefined)}
		/>
		<p class="text-xs text-fg-muted">
			Add AI Model variables in Variables, e.g. one for fast, cheap work.
		</p>
	{/if}
</fieldset>
