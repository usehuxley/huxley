<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuItem } from '#lib/lists/menu.ts';
	import { DropdownMenu } from 'bits-ui';
	import { applyAction, deserialize, enhance } from '$app/forms';
	import { goto, invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Select,
		toast,
		type FilterOption
	} from '@usehuxley/ui';
	import {
		Archive,
		ArchiveRestore,
		Building2,
		CircleDot,
		EllipsisVertical,
		ExternalLink,
		FolderKanban,
		Link,
		Pencil,
		Plus,
		Search,
		SquareArrowOutUpRight,
		Tag as TagIcon,
		Trash2
	} from '@lucide/svelte';
	import { toastMessages } from '#lib/library/editor.svelte.ts';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import TagChip from '#lib/lists/TagChip.svelte';
	import TagsDrawer from '#lib/tags/TagsDrawer.svelte';
	import { countsLine } from '#lib/projects/kinds.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Project = (typeof data.projects)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('engine_project:manage'));
	let canManageTags = $derived(data.user.grantedPermissions.includes('tag:manage'));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	/** The person sees more than one organization: an Organization column, and a filter. */
	let manyOrgs = $derived(
		data.orgs.length > 1 || new Set(data.projects.map((p) => p.orgId)).size > 1
	);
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
	let orgFilter: string[] = $state([]);
	let orgFilterOptions: FilterOption[] = $derived(
		data.orgs
			.map((o) => ({
				value: o.id,
				label: o.name,
				count: data.projects.filter((p) => p.orgId === o.id).length
			}))
			.filter((o) => o.count > 0)
			.toSorted((a, b) => a.label.localeCompare(b.label))
	);
	let anyFilter = $derived(
		query.trim() !== '' || statusFilter.length > 0 || tagFilter.length > 0 || orgFilter.length > 0
	);
	function shown(p: Project): boolean {
		const status = p.archived ? 'archived' : 'active';
		if (statusFilter.length ? !statusFilter.includes(status) : p.archived) return false;
		if (tagFilter.length && !p.tagIds.some((t) => tagFilter.includes(t))) return false;
		if (orgFilter.length && !orgFilter.includes(p.orgId)) return false;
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
		orgFilter = [];
	}
	const href = (p: Project) => resolve('/(app)/engine/studio/[id]', { id: p.id });
	function rowClick(e: MouseEvent, p: Project) {
		if ((e.target as HTMLElement).closest('a, button')) return;
		void goto(href(p));
	}

	// A row's ⋮ menu and "+ Tag" act on one project, through this page's actions.
	let target = $state<Project | null>(null);
	let tagsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	function startOn(p: Project, open: 'tags' | 'rename' | 'delete') {
		target = p;
		if (open === 'tags') tagsOpen = true;
		else if (open === 'rename') renameOpen = true;
		else deleteOpen = true;
	}
	/** The project the drawer or a dialog is for, as it is now (after changes). */
	let current: Project | null = $derived(
		target && (data.projects.find((p) => p.id === target?.id) ?? target)
	);
	async function act(action: string, p: Project): Promise<boolean> {
		const body = new FormData();
		body.append('projectId', p.id);
		const response = await fetch(`${page.url.pathname}?/${action}`, {
			method: 'POST',
			body,
			headers: { 'x-sveltekit-action': 'true' }
		});
		const result = deserialize(await response.text());
		const message =
			result.type === 'success' || result.type === 'failure'
				? (result.data as { message?: string } | undefined)?.message
				: undefined;
		if (result.type === 'success') {
			if (message) toast.push({ title: message, tone: 'success' });
			await invalidateAll();
			return true;
		}
		if (result.type === 'failure') {
			toast.push({ title: message ?? 'Something went wrong.', tone: 'danger' });
		} else {
			await applyAction(result);
		}
		return false;
	}
	async function archive(p: Project) {
		if (p.archived) {
			await act('restore', p);
			return;
		}
		if (!confirm(`Archive ${p.name}? It's hidden from lists and pickers until it's restored.`)) {
			return;
		}
		await act('archive', p);
	}
	async function remove() {
		if (current && (await act('delete', current))) deleteOpen = false;
	}
	async function copyLink(p: Project) {
		try {
			await navigator.clipboard.writeText(new URL(href(p), page.url.origin).href);
			toast.push({ title: 'Link copied.', tone: 'success' });
		} catch {
			toast.push({ title: 'Could not copy the link.', tone: 'danger' });
		}
	}
	const MENU_ITEM =
		'flex cursor-default items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] outline-none data-highlighted:bg-surface-sunken';

	// New project. Its failures show in its dialog; Rename's show as toasts.
	let creating = $state(false);
	let createError = $derived(form && 'create' in form ? form.message : null);
	$effect(() => {
		if (createError) creating = true;
	});
	toastMessages(() => (form && 'create' in form ? null : form));
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
</script>

{#snippet rowMenu(p: Project)}
	<DropdownMenu.Root>
		<DropdownMenu.Trigger
			class="grid size-8 place-items-center rounded-control text-fg-subtle hover:bg-surface hover:text-fg data-[state=open]:bg-surface data-[state=open]:text-fg"
			aria-label="Actions for {p.name}"
		>
			<EllipsisVertical size={16} />
		</DropdownMenu.Trigger>
		<DropdownMenu.Portal>
			<DropdownMenu.Content
				align="end"
				sideOffset={4}
				class="z-50 flex min-w-48 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay outline-none"
				aria-label="Actions for {p.name}"
			>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg">
					{#snippet child({ props })}
						<a {...props} href={href(p)}>
							<SquareArrowOutUpRight size={15} class="text-fg-subtle" /> Open
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg">
					{#snippet child({ props })}
						<a {...props} href={href(p)} target="_blank" rel="noopener">
							<ExternalLink size={15} class="text-fg-subtle" /> Open in New Tab
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => copyLink(p)}>
					<Link size={15} class="text-fg-subtle" /> Copy Link
				</DropdownMenu.Item>
				{#if canManage}
					<DropdownMenu.Separator class="my-1 h-px bg-border" />
					<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => startOn(p, 'rename')}>
						<Pencil size={15} class="text-fg-subtle" /> Rename…
					</DropdownMenu.Item>
					<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => startOn(p, 'tags')}>
						<TagIcon size={15} class="text-fg-subtle" /> Tags…
					</DropdownMenu.Item>
					<DropdownMenu.Separator class="my-1 h-px bg-border" />
					{#if p.archived}
						<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => archive(p)}>
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						</DropdownMenu.Item>
					{:else}
						<DropdownMenu.Item class={menuItem('archive')} onSelect={() => archive(p)}>
							<Archive size={15} /> Archive…
						</DropdownMenu.Item>
					{/if}
					<DropdownMenu.Item class={menuItem('delete')} onSelect={() => startOn(p, 'delete')}>
						<Trash2 size={15} /> Delete…
					</DropdownMenu.Item>
				{/if}
			</DropdownMenu.Content>
		</DropdownMenu.Portal>
	</DropdownMenu.Root>
{/snippet}

<PageTitle title="Studio" />

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Studio</h1>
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
		{#if manyOrgs && orgFilterOptions.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				options={orgFilterOptions}
				bind:selected={orgFilter}
			/>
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
				Clear Filters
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
						{#each manyOrgs ? ['Project', 'Organization', 'Items', 'Updated'] : ['Project', 'Items', 'Updated'] as label (label)}
							<th
								class="border-b border-border px-3 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
							>
								{label}
							</th>
						{/each}
						<th class="w-10 border-b border-border px-1.5 py-2">
							<span class="sr-only">Actions</span>
						</th>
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
									{#each tagsOf(p) as tag (tag.id)}
										<TagChip
											name={tag.name}
											tone={tag.color}
											title="Show only {tag.name}"
											onclick={() => (tagFilter = [tag.id])}
										/>
									{/each}
									{#if canManage}
										<button
											type="button"
											class="h-5 rounded border border-dashed border-border-strong px-1.5 text-[11.5px] font-semibold text-fg-subtle hover:border-accent hover:text-accent"
											onclick={() => startOn(p, 'tags')}
										>
											+ Tag
										</button>
									{/if}
								</div>
							</td>
							{#if manyOrgs}
								<td class="px-3 text-[13px] whitespace-nowrap text-fg-muted">
									{orgName.get(p.orgId) ?? ''}
								</td>
							{/if}
							<td class="px-3 text-[13px] text-fg-muted">{countsLine(p.counts)}</td>
							<td class="px-3 text-[13px] whitespace-nowrap text-fg-muted">{ago(p.updatedAt)}</td>
							<td class="w-10 px-1.5 text-right">{@render rowMenu(p)}</td>
						</tr>
					{:else}
						<tr>
							<td colspan={manyOrgs ? 5 : 4} class="h-[120px] px-4 text-center text-fg-subtle">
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
		{#if createError}<p class="text-sm text-danger" role="alert">{createError}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>

{#if current}
	<TagsDrawer
		bind:open={tagsOpen}
		tags={tagsOf(current)}
		allTags={data.tags}
		canEdit={canManage}
		{canManageTags}
		noun="project"
		description={current.name}
		fields={[['projectId', current.id]]}
	/>
	{#key current.id}
		<RenameDialog
			bind:open={renameOpen}
			name={current.name}
			description={current.description}
			action="?/details"
		>
			{#snippet extra()}
				<input type="hidden" name="projectId" value={current?.id} />
			{/snippet}
		</RenameDialog>
	{/key}
	<Dialog bind:open={deleteOpen} title="Delete {current.name}?">
		<div class="flex flex-col gap-4">
			<p class="text-sm text-fg">
				Its items are kept. They just leave the project and stay in their folders.
			</p>
			<div class="flex justify-end gap-2">
				<Button variant="ghost" onclick={() => (deleteOpen = false)}>Cancel</Button>
				<Button variant="danger" onclick={remove}>Delete Project</Button>
			</div>
		</div>
	</Dialog>
{/if}
