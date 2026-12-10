<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		Button,
		Dialog,
		Field,
		FilterMenu,
		Input,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import { CircleDot, FileType, Plus, TextQuote } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { FORMATS, FORMAT_OPTIONS } from '#lib/snippets/formats.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.snippets)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('snippet:manage'));

	let formatFilter: string[] = $state([]);
	let statusFilter: string[] = $state([]);
	let formatOptions: FilterOption[] = $derived(
		FORMAT_OPTIONS.map((f) => ({
			value: f.value,
			label: f.label,
			count: data.snippets.filter((s) => s.format === f.value).length
		})).filter((o) => o.count > 0 || formatFilter.includes(o.value))
	);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.snippets.filter((s) => !s.archived).length },
		{ value: 'archived', label: 'Archived', count: data.snippets.filter((s) => s.archived).length }
	]);
	const matches = (s: Item) =>
		(!formatFilter.length || formatFilter.includes(s.format)) &&
		(!statusFilter.length || statusFilter.includes(s.archived ? 'archived' : 'active'));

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
	<title>Snippets · Huxley</title>
</svelte:head>

<ItemList
	noun={{ one: 'snippet', many: 'snippets' }}
	items={data.snippets}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(s: Item) => resolve('/(app)/snippets/[id]', { id: s.id })}
	searchText={(s: Item) => `${s.key} ${s.description ?? ''} ${FORMATS[s.format].label}`}
	filtering={formatFilter.length > 0 || statusFilter.length > 0}
	{matches}
	onClearFilters={() => {
		formatFilter = [];
		statusFilter = [];
	}}
	columns={[{ label: 'Key' }, { label: 'Format' }, { label: 'Version' }, { label: 'Updated' }]}
	muted={(s: Item) => s.archived}
	archiving={{
		can: canManage,
		archived: (s: Item) => s.archived,
		consequence: 'Workflows can no longer use it.'
	}}
	emptyDescription={canManage
		? 'Reusable text for workflows: JSON, HTML, Markdown and AI prompts. Every change is kept as a version.'
		: 'None have been added yet.'}
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'snippet' : 'snippets'} · read in workflows with
		<code class="font-mono text-xs">{"{{ snippet('key') }}"}</code>
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New snippet
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu
			label="Format"
			icon={FileType}
			options={formatOptions}
			bind:selected={formatFilter}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
	{/snippet}

	{#snippet badges(s: Item)}
		{#if s.archived}<Chip>Archived</Chip>{/if}
	{/snippet}

	{#snippet cells(s: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{s.key}</td>
		<td class="px-2.5 whitespace-nowrap"><Chip>{FORMATS[s.format].label}</Chip></td>
		<td class="px-2.5 whitespace-nowrap">
			<VersionCell currentVersion={s.currentVersion} draftChanged={s.draftChanged} />
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(s.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<TextQuote size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New snippet">
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<Field label="Name" for="name">
			<Input id="name" name="name" required maxlength={200} />
		</Field>
		<Field label="Key" for="key" hint="Optional: made from the name">
			<Input id="key" name="key" maxlength={64} pattern="[a-z][a-z0-9\-]*" />
		</Field>
		<Field label="Format" for="format">
			<Select id="format" name="format" options={FORMAT_OPTIONS} value="text" />
		</Field>
		{#if data.orgs.length > 1}
			<Field label="Organization" for="orgId">
				<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={orgId} />
		{/if}
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>
