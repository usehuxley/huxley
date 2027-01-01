<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, FilterMenu, type FilterOption } from '@usehuxley/ui';
	import { CircleDot, ClipboardList, LayoutGrid, Plus } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.forms)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('form:manage'));

	/** Where a form is offered besides the Forms page. */
	const ACTION_ON: Record<string, string> = {
		client: 'Clients',
		contact: 'Contacts',
		ticket: 'Tickets'
	};
	const shownIn = (f: Item) =>
		[f.portal ? 'portal' : null, f.actionFor ? 'action' : null].filter((x) => x !== null);

	let whereFilter: string[] = $state([]);
	let statusFilter: string[] = $state([]);
	let whereOptions: FilterOption[] = $derived(
		[
			['portal', 'Client portal'],
			['action', 'Actions on records'],
			['staff', 'Staff only']
		].map(([value, label]) => ({
			value,
			label,
			count: data.forms.filter((f) =>
				value === 'staff' ? !shownIn(f).length : shownIn(f).includes(value)
			).length
		}))
	);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.forms.filter((f) => !f.archived).length },
		{ value: 'archived', label: 'Archived', count: data.forms.filter((f) => f.archived).length }
	]);
	function matches(f: Item): boolean {
		if (
			whereFilter.length &&
			!whereFilter.some((w) => (w === 'staff' ? !shownIn(f).length : shownIn(f).includes(w)))
		)
			return false;
		if (statusFilter.length && !statusFilter.includes(f.archived ? 'archived' : 'active'))
			return false;
		return true;
	}

	let creating = $state(false);
	openFromAddress(() => (creating = true));
	$effect(() => {
		if (form?.message) creating = true;
	});
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
</script>

<PageTitle title="Forms" />

<ItemList
	noun={{ one: 'form', many: 'forms' }}
	items={data.forms}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(f: Item) => resolve('/(app)/forms/[id]', { id: f.id })}
	searchText={(f: Item) =>
		`${f.key} ${f.description ?? ''} ${f.portalCategory ?? ''} ${f.actionFor ?? ''}`}
	filtering={whereFilter.length > 0 || statusFilter.length > 0}
	{matches}
	onClearFilters={() => {
		whereFilter = [];
		statusFilter = [];
	}}
	columns={[
		{ label: 'Version', sort: (i: Item) => i.currentVersion },
		{ label: 'Shown in', title: 'Besides the Forms page' },
		{ label: 'Updated', sort: (i: Item) => i.updatedAt },
		...(canManage ? [{ label: '', align: 'right' as const }] : [])
	]}
	muted={(f: Item) => f.archived}
	archiving={{
		can: canManage,
		archived: (f: Item) => f.archived,
		consequence: 'It can no longer be filled in.'
	}}
	deleting={{ can: canManage, consequence: 'Its links and submissions are deleted too.' }}
	emptyDescription="Forms collect what a workflow needs: fill one in to start the workflows that listen for it."
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'form' : 'forms'} · {scope.filter((f) => f.portal && !f.archived).length} in
		the client portal
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New Form
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu
			label="Shown In"
			icon={LayoutGrid}
			options={whereOptions}
			bind:selected={whereFilter}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
	{/snippet}

	{#snippet badges(f: Item)}
		{#if f.archived}<Chip>Archived</Chip>{/if}
	{/snippet}

	{#snippet cells(f: Item)}
		<td class="px-2.5 whitespace-nowrap">
			<VersionCell currentVersion={f.currentVersion} draftChanged={f.draftChanged} />
		</td>
		<td class="px-2.5 whitespace-nowrap">
			<div class="flex items-center gap-1">
				{#if f.portal}
					<Chip tone="info" title="Offered to client contacts in the portal">
						Portal{f.portalCategory ? ` · ${f.portalCategory}` : ''}
					</Chip>
				{/if}
				{#if f.actionFor}
					<Chip title="Run from a record as an Action">
						Action on {ACTION_ON[f.actionFor] ?? f.actionFor}
					</Chip>
				{/if}
				{#if !f.portal && !f.actionFor}
					<span class="text-[13px] text-fg-subtle">Staff only</span>
				{/if}
			</div>
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(f.updatedAt)}</td>
		{#if canManage}
			<td class="px-2.5 text-right whitespace-nowrap">
				<a
					href={resolve('/(app)/forms/[id]/edit', { id: f.id })}
					class="text-[13px] font-semibold text-accent hover:underline"
				>
					Edit
				</a>
			</td>
		{/if}
	{/snippet}

	{#snippet emptyIcon()}<ClipboardList size={20} />{/snippet}
</ItemList>

<Dialog
	bind:open={creating}
	title="New Form"
	description="Add its fields next, then the workflows that run when it's filled in."
>
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<OrgProjectFields
			orgs={data.orgs}
			projects={data.projects}
			canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
			bind:orgId
		/>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>
