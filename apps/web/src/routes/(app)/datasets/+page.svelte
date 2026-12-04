<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import { Database, Plus } from '@lucide/svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.datasets)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('dataset:manage'));
	let canQuery = $derived(data.user.grantedPermissions.includes('platform:datasets:sql'));
	const types = ['text', 'integer', 'number', 'boolean', 'timestamp', 'date', 'json', 'uuid'].map(
		(t) => ({ value: t, label: t })
	);
	let columns = $state([{ name: '', type: 'text', key: true }]);

	let creating = $state(false);
	$effect(() => {
		if (form?.message) creating = true;
	});
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
</script>

<svelte:head>
	<title>Datasets · Huxley</title>
</svelte:head>

<ItemList
	noun={{ one: 'dataset', many: 'datasets' }}
	items={data.datasets}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	href={(d: Item) => resolve('/(app)/datasets/[id]', { id: d.id })}
	searchText={(d: Item) =>
		`${d.key} ${d.description ?? ''} ${d.columns.map((c) => c.name).join(' ')}`}
	columns={[{ label: 'Key' }, { label: 'Columns' }, { label: 'Updated' }]}
	emptyDescription="Typed tables of data kept in Huxley, synced from integrations or written by workflows, for workflows and forms to use."
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'dataset' : 'datasets'} · each organization sees only its own rows
		{#if canQuery}
			·
			<a href={resolve('/(app)/datasets/sql')} class="text-accent hover:underline">
				SQL console
			</a>{/if}
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New dataset
			</Button>
		{/if}
	{/snippet}

	{#snippet cells(d: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{d.key}</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap">
			{d.columns.length}
			{d.columns.length === 1 ? 'column' : 'columns'}
			{#if d.primaryKey.length}
				<span class="text-fg-subtle">
					· key <span class="font-mono text-xs">{d.primaryKey.join(', ')}</span>
				</span>
			{/if}
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(d.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<Database size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New dataset">
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<Field label="Name" for="name">
			<Input id="name" name="name" required maxlength={200} />
		</Field>
		{#if data.orgs.length > 1}
			<Field label="Organization" for="orgId">
				<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={orgId} />
		{/if}
		<fieldset class="flex flex-col gap-2">
			<legend class="text-sm font-medium text-fg">Columns</legend>
			<p class="text-xs text-fg-muted">
				Lowercase letters, digits and underscores. Key columns identify a row within an
				organization: writing a row with the same key updates it.
			</p>
			{#each columns as column, i (i)}
				<div class="flex flex-wrap items-end gap-3">
					<Field label="Column {i + 1}" for="column-{i}">
						<Input
							id="column-{i}"
							name="columnName"
							bind:value={column.name}
							pattern="[a-z][a-z0-9_]*"
							maxlength={63}
						/>
					</Field>
					<Field label="Type" for="type-{i}">
						<Select id="type-{i}" name="columnType" options={types} bind:value={column.type} />
					</Field>
					<label class="flex items-center gap-1.5 pb-2 text-sm">
						<input type="checkbox" name="columnKey" value={i} bind:checked={column.key} /> Key
					</label>
					{#if columns.length > 1}
						<Button type="button" variant="ghost" size="sm" onclick={() => columns.splice(i, 1)}>
							Remove
						</Button>
					{/if}
				</div>
			{/each}
			<div>
				<Button
					type="button"
					variant="secondary"
					size="sm"
					onclick={() => columns.push({ name: '', type: 'text', key: false })}
				>
					Add column
				</Button>
			</div>
		</fieldset>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>
