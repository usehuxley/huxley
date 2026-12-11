<script lang="ts">
	import { enhance } from '$app/forms';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import { CircleDot, FolderKanban, Plus, Search, Tag as TagIcon } from '@lucide/svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import TagChip from '#lib/lists/TagChip.svelte';
	import { countsLine } from '#lib/projects/kinds.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Project = (typeof data.projects)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('engine_project:manage'));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	let manyOrgs = $derived(new Set(data.projects.map((p) => p.orgId)).size > 1);
	let tagById = $derived(new Map(data.tags.map((t) => [t.id, t])));
	const tagsOf = (p: Project) =>
		p.tagIds
			.map((id) => tagById.get(id))
			.filter((t) => !!t)
			.toSorted((a, b) => a.name.localeCompare(b.name));

	// Search and filters. Archived projects only show when Status asks for them.
	let query = $state('');
	let statusFilter: string[] = $state([]);
	let tagFilter: string[] = $state([]);
	let archivedCount = $derived(data.projects.filter((p) => p.archived).length);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.projects.length - archivedCount },
		{ value: 'archived', label: 'Archived', count: archivedCount }
	]);
	let tagOptions: FilterOption[] = $derived(
		data.tags
			.map((t) => ({
				value: t.id,
				label: t.name,
				count: data.projects.filter((p) => p.tagIds.includes(t.id)).length
			}))
			.filter((o) => o.count > 0)
			.toSorted((a, b) => a.label.localeCompare(b.label))
	);
	let anyFilter = $derived(query.trim() !== '' || statusFilter.length > 0 || tagFilter.length > 0);
	function shown(p: Project): boolean {
		const status = p.archived ? 'archived' : 'active';
		if (statusFilter.length ? !statusFilter.includes(status) : p.archived) return false;
		if (tagFilter.length && !p.tagIds.some((t) => tagFilter.includes(t))) return false;
		const q = query.trim().toLowerCase();
		if (!q) return true;
		return [p.name, p.key, p.description ?? '', ...tagsOf(p).map((t) => t.name)]
			.join(' ')
			.toLowerCase()
			.includes(q);
	}
	let rows = $derived(data.projects.filter(shown).toSorted((a, b) => a.name.localeCompare(b.name)));
	function clearFilters() {
		query = '';
		statusFilter = [];
		tagFilter = [];
	}
	const href = (p: Project) => resolve('/(app)/engine/projects/[id]', { id: p.id });
	function rowClick(e: MouseEvent, p: Project) {
		if ((e.target as HTMLElement).closest('a, button')) return;
		void goto(href(p));
	}

	// New project.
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
	<title>Projects · Huxley</title>
</svelte:head>

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Projects</h1>
			<p class="mt-1 text-[13.5px] text-fg-subtle">
				Engine projects group the workflows, forms, scripts, snippets and datasets you work on
				together. Each item stays in its own folder too.
			</p>
		</div>
		{#if canManage}
			<div class="ml-auto flex flex-wrap items-center gap-2">
				<Button variant="primary" onclick={() => (creating = true)}>
					<Plus size={15} /> New Project
				</Button>
			</div>
		{/if}
	</div>

	<div class="mb-2.5 flex flex-wrap items-center gap-2">
		<label
			class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search projects"
				aria-label="Search projects"
				autocomplete="off"
				bind:value={query}
			/>
		</label>
		{#if tagOptions.length}
			<FilterMenu label="Tags" icon={TagIcon} options={tagOptions} bind:selected={tagFilter}>
				{#snippet item(option: { value: string; label: string })}
					<TagChip name={option.label} tone={tagById.get(option.value)?.color} />
				{/snippet}
			</FilterMenu>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
		{#if anyFilter}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear filters
			</button>
		{/if}
		{#if archivedCount && !statusFilter.includes('archived')}
			<span class="ml-auto text-[12.5px] text-fg-subtle">
				{archivedCount} archived {archivedCount === 1 ? 'project' : 'projects'} hidden
			</span>
		{/if}
	</div>

	{#if data.projects.length === 0}
		<div class="rounded-card border border-border bg-surface">
			<EmptyState
				title="No projects yet"
				description="Make a project to keep a workflow, its forms, scripts, snippets and datasets together."
			>
				{#snippet icon()}<FolderKanban size={20} />{/snippet}
			</EmptyState>
		</div>
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full min-w-[760px] border-collapse text-sm" aria-label="Projects">
				<thead>
					<tr>
						{#each ['Project', 'Items', 'Updated'] as label (label)}
							<th
								class="border-b border-border px-3 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
							>
								{label}
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each rows as p (p.id)}
						<tr
							class="cursor-pointer border-b border-border last:border-b-0 hover:bg-surface-sunken"
							onclick={(e) => rowClick(e, p)}
						>
							<td class="h-[58px] px-3 py-1.5">
								<div class="flex items-center gap-2">
									<FolderKanban size={16} class="text-accent" aria-hidden="true" />
									<a
										href={href(p)}
										class="font-bold hover:underline {p.archived ? 'text-fg-subtle' : 'text-fg'}"
									>
										{p.name}
									</a>
									<code class="font-mono text-xs text-fg-muted">{p.key}</code>
									{#if p.archived}<Chip>Archived</Chip>{/if}
								</div>
								<div class="mt-1 flex flex-wrap items-center gap-1.5">
									{#if manyOrgs}
										<span class="text-xs text-fg-subtle">{orgName.get(p.orgId) ?? ''}</span>
									{/if}
									{#each tagsOf(p) as tag (tag.id)}
										<TagChip
											name={tag.name}
											tone={tag.color}
											title="Show only {tag.name}"
											onclick={() => (tagFilter = [tag.id])}
										/>
									{/each}
								</div>
							</td>
							<td class="px-3 text-[13px] text-fg-muted">{countsLine(p.counts)}</td>
							<td class="px-3 text-[13px] whitespace-nowrap text-fg-muted">{ago(p.updatedAt)}</td>
						</tr>
					{:else}
						<tr>
							<td colspan="3" class="h-[120px] px-4 text-center text-fg-subtle">
								{anyFilter ? 'No projects match these filters.' : 'Every project is archived.'}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>

<Dialog
	bind:open={creating}
	title="New project"
	description="Group the items you work on together. They stay in their own folders."
>
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<Field label="Description" for="description" hint="Optional.">
			<textarea
				id="description"
				name="description"
				rows="3"
				maxlength="2000"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg focus:border-accent focus:outline-none"
			></textarea>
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
