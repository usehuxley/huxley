<!--
	Changes a dataset's columns: add, rename, retype and remove them, and
	choose the key. Removing a column (its values go) or changing a type
	(values that don't convert refuse the change) is confirmed first.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import {
		COLUMN_TYPES,
		isDestructive,
		planColumns,
		type Column,
		type ColumnPlan,
		type EditedColumn
	} from './columns.ts';

	interface Props {
		columns: Column[];
		primaryKey: string[];
		message?: string | null;
	}

	let { columns, primaryKey, message = null }: Props = $props();

	const types = COLUMN_TYPES.map((t) => ({ value: t, label: t }));
	const fresh = (): EditedColumn[] =>
		columns.map((c) => ({
			from: c.name,
			name: c.name,
			type: c.type,
			key: primaryKey.includes(c.name)
		}));
	// Edited in place (deeply), so state; it starts again from the saved
	// columns whenever they change.
	// eslint-disable-next-line svelte/prefer-writable-derived
	let rows = $state<EditedColumn[]>([]);
	$effect.pre(() => {
		rows = fresh();
	});
	let plan = $derived(planColumns(columns, rows));
	let changed = $derived(
		plan.added.length +
			plan.removed.length +
			plan.retyped.length +
			Object.keys(plan.renames).length >
			0 || plan.primaryKey.join() !== primaryKey.join()
	);

	let formEl: HTMLFormElement | undefined = $state();
	let confirming = $state(false);
	let confirmed = false;
	let shown = $state<ColumnPlan | null>(null);
</script>

<form
	bind:this={formEl}
	method="POST"
	action="?/columns"
	class="flex flex-col gap-3"
	aria-label="Edit columns"
	use:enhance={({ cancel }) => {
		if (isDestructive(plan) && !confirmed) {
			shown = plan;
			confirming = true;
			cancel();
			return;
		}
		confirmed = false;
		return ({ update }) => update({ reset: false });
	}}
>
	<p class="text-xs text-fg-muted">
		Lowercase letters, digits and underscores. Renamed columns keep their values. Key columns
		identify a row within an organization.
	</p>
	{#each rows as row, i (i)}
		<div class="flex flex-wrap items-end gap-3">
			<input type="hidden" name="columnFrom" value={row.from} />
			<Field label="Column {i + 1}" for="edit-column-{i}">
				<Input
					id="edit-column-{i}"
					name="columnName"
					bind:value={row.name}
					pattern="[a-z][a-z0-9_]*"
					maxlength={63}
				/>
			</Field>
			<Field label="Type" for="edit-type-{i}">
				<Select id="edit-type-{i}" name="columnType" options={types} bind:value={row.type} />
			</Field>
			<label class="flex items-center gap-1.5 pb-2 text-sm">
				<input type="checkbox" name="columnKey" value={i} bind:checked={row.key} /> Key
			</label>
			{#if rows.length > 1}
				<Button
					type="button"
					variant="ghost"
					size="sm"
					aria-label="Remove column {row.name || i + 1}"
					onclick={() => rows.splice(i, 1)}
				>
					Remove
				</Button>
			{/if}
			{#if row.from && row.name && row.name !== row.from}
				<span class="pb-2 text-xs text-fg-muted">was {row.from}</span>
			{:else if !row.from}
				<span class="pb-2 text-xs text-fg-muted">new</span>
			{/if}
		</div>
	{/each}
	<div class="flex flex-wrap gap-2">
		<Button
			type="button"
			variant="secondary"
			size="sm"
			onclick={() => rows.push({ from: '', name: '', type: 'text', key: false })}
		>
			Add Column
		</Button>
		<Button type="submit" size="sm" disabled={!changed}>Save Columns</Button>
		{#if changed}
			<Button type="button" variant="ghost" size="sm" onclick={() => (rows = fresh())}>
				Undo Changes
			</Button>
		{/if}
	</div>
	{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
</form>

<Dialog bind:open={confirming} title="Change Existing Columns?">
	{#if shown}
		<div class="flex flex-col gap-2 text-sm text-fg">
			{#if shown.removed.length}
				<p>
					<span class="font-medium text-danger">Removed, with their values in every row:</span>
					<span class="font-mono">{shown.removed.join(', ')}</span>. This can't be undone.
				</p>
			{/if}
			{#if shown.retyped.length}
				<p>
					<span class="font-medium">New types:</span>
					{#each shown.retyped as r, i (r.name)}<span class="font-mono">
							{r.name} ({r.from} → {r.to})
						</span>{i < shown.retyped.length - 1 ? ', ' : ''}{/each}. Existing values are converted;
					if any can't be, nothing changes and you'll see why.
				</p>
			{/if}
			<p class="text-fg-muted">
				Workflows, syncs and reports that use these columns may need changing too.
			</p>
		</div>
	{/if}
	{#snippet footer()}
		<Button variant="ghost" onclick={() => (confirming = false)}>Cancel</Button>
		<Button
			variant="danger"
			onclick={() => {
				confirming = false;
				confirmed = true;
				formEl?.requestSubmit();
			}}
		>
			Save Changes
		</Button>
	{/snippet}
</Dialog>
