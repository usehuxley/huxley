<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, Field, FilterMenu, Select, type FilterOption } from '@usehuxley/ui';
	import { CircleDot, Code, FileCode, Plus } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.scripts)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('script:manage'));

	const languages = [
		{ value: 'pwsh', label: 'PowerShell 7' },
		{ value: 'python', label: 'Python 3' },
		{ value: 'javascript', label: 'JavaScript (Node.js)' }
	];
	const languageLabel = (l: string) =>
		l === 'pwsh' ? 'PowerShell' : l === 'javascript' ? 'JavaScript' : 'Python';

	let languageFilter: string[] = $state([]);
	let statusFilter: string[] = $state([]);
	let languageOptions: FilterOption[] = $derived(
		languages.map((l) => ({
			value: l.value,
			label: languageLabel(l.value),
			count: data.scripts.filter((s) => s.language === l.value).length
		}))
	);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.scripts.filter((s) => !s.archived).length },
		{ value: 'archived', label: 'Archived', count: data.scripts.filter((s) => s.archived).length }
	]);
	const matches = (s: Item) =>
		(!languageFilter.length || languageFilter.includes(s.language)) &&
		(!statusFilter.length || statusFilter.includes(s.archived ? 'archived' : 'active'));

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

<PageTitle title="Scripts" />

<ItemList
	noun={{ one: 'script', many: 'scripts' }}
	items={data.scripts}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(s: Item) => resolve('/(app)/scripts/[id]', { id: s.id })}
	searchText={(s: Item) => `${s.key} ${s.description ?? ''} ${languageLabel(s.language)}`}
	filtering={languageFilter.length > 0 || statusFilter.length > 0}
	{matches}
	onClearFilters={() => {
		languageFilter = [];
		statusFilter = [];
	}}
	columns={[
		{ label: 'Language', sort: (i: Item) => languageLabel(i.language) },
		{ label: 'Version', sort: (i: Item) => i.currentVersion },
		{ label: 'Updated', sort: (i: Item) => i.updatedAt }
	]}
	muted={(s: Item) => s.archived}
	archiving={{
		can: canManage,
		archived: (s: Item) => s.archived,
		consequence: 'Workflows can no longer use it.'
	}}
	deleting={{ can: canManage }}
	emptyDescription="PowerShell, Python and JavaScript scripts that workflows run in sandboxed runners. Every change is kept as a version."
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'script' : 'scripts'} · run in sandboxed runners, shared with the organizations
		below
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New Script
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu
			label="Language"
			icon={Code}
			options={languageOptions}
			bind:selected={languageFilter}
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
		<td class="px-2.5 whitespace-nowrap"><Chip>{languageLabel(s.language)}</Chip></td>
		<td class="px-2.5 whitespace-nowrap">
			<VersionCell currentVersion={s.currentVersion} draftChanged={s.draftChanged} />
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(s.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<FileCode size={20} />{/snippet}
</ItemList>

<Dialog
	bind:open={creating}
	title="New Script"
	description="It starts with a small example in its language."
>
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<Field label="Language" for="language">
			<Select id="language" name="language" options={languages} value="pwsh" />
		</Field>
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
