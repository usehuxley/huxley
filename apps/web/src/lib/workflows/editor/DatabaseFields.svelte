<!--
	Which database a SQL step uses, and through which connection (ADR-143):
	those the workflow's organization can use, from Integrations.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import type { components } from '@usehuxley/api-client';
	import { engineLabel, placeholders } from '#lib/integrations/databases.ts';
	import type { Step } from './catalog.ts';
	import type { EditorContext } from './context.ts';

	type DatabaseOption = components['schemas']['DatabaseOption'];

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
	let databaseKey = $derived(text(step.database));
	let connectionKey = $derived(text(step.connection));
	let id = $derived(`db-${text(step.id) || 'step'}`);
	let family = $derived(
		step.type === 'redis.command'
			? 'redis'
			: String(step.type).startsWith('nosql.')
				? 'nosql'
				: 'sql'
	);

	let databases: DatabaseOption[] = $state([]);
	let loadedFor = $state('');
	$effect(() => {
		const orgId = editor.orgId;
		if (!orgId || loadedFor === `${orgId}/${family}`) return;
		loadedFor = `${orgId}/${family}`;
		void fetch(
			`${resolve('/(app)/integrations/databases')}?${new URLSearchParams({ orgId, family })}`
		)
			.then((r) => (r.ok ? r.json() : []))
			.then((list: DatabaseOption[]) => (databases = list));
	});
	let chosen = $derived(databases.find((d) => d.key === databaseKey));
	let known = $derived(!databaseKey || chosen !== undefined || databases.length === 0);
</script>

<fieldset class="flex flex-col gap-2" data-testid="database-fields">
	<legend class="sr-only">Database</legend>
	<label for="{id}-database" class="text-sm font-medium text-fg">Database</label>
	<select
		id="{id}-database"
		class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
		value={databaseKey}
		disabled={editor.readonly}
		onchange={(e) => {
			set('database', e.currentTarget.value);
			set('connection', undefined);
		}}
	>
		<option value="" disabled>Choose a database</option>
		{#each databases as database (database.key)}
			<option value={database.key}>
				{database.name} ({engineLabel(database.profile.engine)})
			</option>
		{/each}
		{#if !known}
			<option value={databaseKey}>{databaseKey} (not found)</option>
		{/if}
	</select>
	{#if chosen && family !== 'sql'}
		<p class="text-xs text-fg-muted">
			{chosen.profile.readOnly
				? family === 'redis'
					? 'Read only: only commands that read run.'
					: 'Read only: only finds and gets run.'
				: ''}
		</p>
	{:else if chosen}
		<p class="text-xs text-fg-muted">
			{chosen.profile.readOnly ? 'Read only. ' : ''}Placeholders: {placeholders(
				chosen.profile.engine
			)}, filled from Parameters in order.
		</p>
	{:else if databases.length === 0 && loadedFor}
		<p class="text-xs text-fg-muted">No databases here yet: add one under Integrations.</p>
	{/if}
	<label for="{id}-connection" class="text-sm font-medium text-fg">Connection</label>
	<select
		id="{id}-connection"
		class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
		value={connectionKey}
		disabled={editor.readonly || !chosen}
		onchange={(e) => set('connection', e.currentTarget.value || undefined)}
	>
		<option value="">The nearest (the run's organization first)</option>
		{#each chosen?.connections ?? [] as connection (connection.id)}
			<option value={connection.key}>{connection.name}</option>
		{/each}
	</select>
</fieldset>
