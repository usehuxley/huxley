<!--
	A storage step's target (ADR-142): the storage integration and,
	optionally, the connection. Both are fixed on the step (not
	expressions); the rest of the step's settings are ordinary fields.
-->
<script lang="ts">
	import type { Step } from './catalog.ts';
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

	const text = (v: unknown) => (typeof v === 'string' ? v : '');
	let storageKey = $derived(text(step.storage));
	let connectionKey = $derived(text(step.connection));
	let choices = $derived(editor.storages ?? []);
	let chosen = $derived(choices.find((s) => s.key === storageKey));
	const control = 'rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg';

	function chooseStorage(key: string) {
		set('storage', key);
		set('connection', undefined);
	}
</script>

<div class="flex flex-col gap-1">
	<label for="step-field-storage" class="text-sm font-medium text-fg">Storage</label>
	<select
		id="step-field-storage"
		class={control}
		value={storageKey}
		disabled={editor.readonly}
		onchange={(e) => chooseStorage(e.currentTarget.value)}
	>
		<option value="">Choose storage…</option>
		{#each choices as s (s.key)}
			<option value={s.key}>{s.name}</option>
		{/each}
		{#if storageKey && !chosen}
			<option value={storageKey}>{storageKey}{editor.readonly ? '' : ' (not found here)'}</option>
		{/if}
	</select>
	{#if choices.length === 0 && !editor.readonly}
		<p class="text-xs text-fg-muted">
			No storage here yet: add it under Integrations (Add Integration, then Add Storage).
		</p>
	{:else if chosen}
		<p class="text-xs text-fg-muted">
			{chosen.provider === 's3' ? 'S3' : 'Azure Blob'}{chosen.bucket
				? ` · default ${chosen.provider === 's3' ? 'bucket' : 'container'} ${chosen.bucket}`
				: ''}
		</p>
	{/if}
</div>

{#if chosen}
	<div class="flex flex-col gap-1">
		<label for="step-field-connection" class="text-sm font-medium text-fg">Connection</label>
		<select
			id="step-field-connection"
			class={control}
			value={connectionKey}
			disabled={editor.readonly}
			onchange={(e) => set('connection', e.currentTarget.value || undefined)}
		>
			<option value="">
				The nearest one{chosen.connections[0] ? ` (${chosen.connections[0].name})` : ''}
			</option>
			{#each chosen.connections as c (c.key)}
				<option value={c.key}>{c.name}{c.shared ? ' · shared' : ''}</option>
			{/each}
			{#if connectionKey && !chosen.connections.some((c) => c.key === connectionKey)}
				<option value={connectionKey}>{connectionKey}</option>
			{/if}
		</select>
		{#if chosen.connections.length === 0}
			<p class="text-xs text-danger" role="alert">
				No connection this organization can use: add one on the storage's integration page.
			</p>
		{/if}
	</div>
{/if}
