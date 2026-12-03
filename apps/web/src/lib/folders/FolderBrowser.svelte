<!--
	A list of workflows, forms, scripts or datasets with its folder tree:
	choosing a folder shows what's in it, and people who may change them can
	make, rename, move and delete folders and move items between them. The
	page's actions come from `folderActions` (#lib/server/folders.ts).

	A folder's count and list include what's in its subfolders.

	With `tagging`, items show their (shared) tags, the tags in use are listed
	under the folders to filter by, and people who may change items can tag
	several at once.

	Folders with subfolders start collapsed (so built-in packs' folders don't
	fill the page); what's expanded is remembered per list in this browser.
-->
<script lang="ts" generics="T extends FolderItem">
	import type { Snippet } from 'svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		toast,
		type BadgeTone
	} from '@usehuxley/ui';
	import {
		ChevronDown,
		ChevronRight,
		Folder as FolderIcon,
		FolderPlus,
		Lock,
		Pencil,
		Trash2
	} from '@lucide/svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import type { components } from '@usehuxley/api-client';
	import type { FolderItem } from './types.ts';

	type Folder = components['schemas']['Folder'];
	type Tag = components['schemas']['Tag'];
	type ItemTag = components['schemas']['ItemTag'];

	interface Props {
		/** The items, e.g. "workflows" (in titles and messages). */
		plural: string;
		items: T[];
		folders: Folder[];
		orgs: { id: string; name: string }[];
		canWrite: boolean;
		/** When search or a filter is active: matching items, from every folder. */
		matches?: (item: T) => boolean;
		searching?: boolean;
		/** Search fields and filters, above the list. */
		toolbar?: Snippet;
		/** One item's row; `path` is its folder when the list spans folders. */
		row: Snippet<[T, string | undefined]>;
		/** The empty state's icon. */
		emptyIcon: Snippet;
		/** What to say when there are no items at all. */
		emptyDescription: string;
		/** The shared tags, and which items carry which. */
		tagging?: { tags: Tag[]; itemTags: ItemTag[] };
		/** May make new tags (`tag:manage`). */
		canManageTags?: boolean;
	}

	let {
		plural,
		items,
		folders,
		orgs,
		canWrite,
		matches = () => true,
		searching = false,
		toolbar,
		row,
		emptyIcon,
		emptyDescription,
		tagging,
		canManageTags = false
	}: Props = $props();

	const capitalized = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
	let orgName = $derived(new Map(orgs.map((o) => [o.id, o.name])));

	// The folder tree, and which part of it is shown.
	let byId = $derived(new Map(folders.map((f) => [f.id, f])));
	let selected: string = $state('all'); // 'all', 'unfiled', a folder's id, or 'tag:' and a tag's id
	let folder = $derived(byId.get(selected));

	// Tags: each item's, and the ones in use here (with how many carry each).
	let tags = $derived(tagging?.tags ?? []);
	let tagsOf = $derived.by(() => {
		const tagById = new Map(tags.map((t) => [t.id, t]));
		const of: Record<string, Tag[]> = {};
		for (const { itemId, tagId } of tagging?.itemTags ?? []) {
			const tag = tagById.get(tagId);
			if (tag) (of[itemId] ??= []).push(tag);
		}
		for (const list of Object.values(of)) list.sort((a, b) => a.name.localeCompare(b.name));
		return of;
	});
	let usedTags = $derived(
		tags
			.map((tag) => ({
				tag,
				count: items.filter((i) => tagsOf[i.id]?.some((t) => t.id === tag.id)).length
			}))
			.filter((t) => t.count > 0)
			.sort((a, b) => a.tag.name.localeCompare(b.tag.name))
	);
	let selectedTag = $derived(
		selected.startsWith('tag:') ? tags.find((t) => `tag:${t.id}` === selected) : undefined
	);
	let treeOrgs = $derived([...new Set(folders.map((f) => f.orgId))]);
	const children = (parent: string | null, org: string) =>
		folders.filter((f) => (f.parentId ?? null) === parent && f.orgId === org);
	const hasChildren = (f: Folder) => folders.some((c) => c.parentId === f.id);

	// Each folder with every folder below it, and the items in all of them.
	let within = $derived.by(() => {
		const collect = (id: string, seen: string[]): string[] => {
			if (seen.includes(id)) return seen; // a cycle can't happen, but never loop
			seen.push(id);
			for (const c of folders) if (c.parentId === id) collect(c.id, seen);
			return seen;
		};
		return new Map(folders.map((f) => [f.id, new Set(collect(f.id, []))]));
	});
	const total = (f: Folder) =>
		[...(within.get(f.id) ?? [f.id])].reduce((n, id) => n + (byId.get(id)?.items ?? 0), 0);

	// Which folders (and organizations' groups) are open. Folders start
	// collapsed; organizations' groups start open.
	const storageKey = $derived(`huxley:folders:${plural}`);
	let expanded = new SvelteSet<string>();
	let closedOrgs = new SvelteSet<string>();
	let restored = false;
	$effect(() => {
		if (restored) return;
		restored = true;
		try {
			const saved = JSON.parse(localStorage.getItem(storageKey) ?? '{}') as {
				open?: string[];
				closedOrgs?: string[];
			};
			for (const id of saved.open ?? []) expanded.add(id);
			for (const id of saved.closedOrgs ?? []) closedOrgs.add(id);
		} catch {
			// Nothing saved, or storage is unavailable: everything starts collapsed.
		}
	});
	function remember() {
		try {
			localStorage.setItem(
				storageKey,
				JSON.stringify({ open: [...expanded], closedOrgs: [...closedOrgs] })
			);
		} catch {
			// Storage is unavailable: it's just not remembered.
		}
	}
	function toggle(set: SvelteSet<string>, id: string) {
		if (set.has(id)) set.delete(id);
		else set.add(id);
		remember();
	}
	/** Opens `id` and every folder above it. */
	function reveal(id: string | undefined) {
		let f = id ? byId.get(id) : undefined;
		while (f) {
			expanded.add(f.id);
			closedOrgs.delete(f.orgId);
			f = f.parentId ? byId.get(f.parentId) : undefined;
		}
		remember();
	}

	function path(f: Folder): string {
		const parent = f.parentId ? byId.get(f.parentId) : undefined;
		return parent ? `${path(parent)} / ${f.name}` : f.name;
	}

	let shown = $derived(
		items.filter((item) => {
			if (searching) return matches(item);
			if (selected === 'all') return true;
			if (selected === 'unfiled') return !item.folderId;
			if (selectedTag) return !!tagsOf[item.id]?.some((t) => t.id === selectedTag.id);
			return !!item.folderId && !!within.get(selected)?.has(item.folderId);
		})
	);
	let unfiled = $derived(items.filter((i) => !i.folderId).length);

	// Moving or tagging: choose items, then a folder of their organization or
	// a tag.
	let mode: 'move' | 'tag' | null = $state(null);
	let choosing = $derived(mode !== null);
	function choose(next: 'move' | 'tag') {
		mode = mode === next ? null : next;
		chosen = [];
	}
	let tagChoice = $state('');
	let tagOptions = $derived([
		...tags.map((t) => ({ value: t.id, label: t.name })),
		...(canManageTags ? [{ value: 'new', label: 'New tag…' }] : [])
	]);
	let canTag = $derived(!!tagging && (tags.length > 0 || canManageTags));
	let chosen: string[] = $state([]);
	let chosenOrgs = $derived(
		new Set(items.filter((i) => chosen.includes(i.id)).map((i) => i.orgId))
	);
	let moveTo = $state('');
	let moveOptions = $derived([
		{ value: '', label: 'Unfiled (no folder)' },
		...folders
			.filter((f) => !f.system && (chosenOrgs.size !== 1 || chosenOrgs.has(f.orgId)))
			.map((f) => ({
				value: f.id,
				label: treeOrgs.length > 1 ? `${path(f)} (${orgName.get(f.orgId) ?? ''})` : path(f)
			}))
	]);

	// Making, renaming and moving folders.
	let folderOpen = $state(false);
	let editing: Folder | null = $state(null);
	let folderName = $state('');
	let folderOrg = $state('');
	let folderParent = $state('');
	let orgOptions = $derived(orgs.map((o) => ({ value: o.id, label: o.name })));
	let parentOptions = $derived([
		{ value: '', label: 'Top level' },
		...folders
			.filter(
				(f) =>
					!f.system &&
					f.orgId === folderOrg &&
					f.id !== editing?.id &&
					!(editing && path(f).startsWith(`${path(editing)} / `))
			)
			.map((f) => ({ value: f.id, label: path(f) }))
	]);
	/** A new folder: at the top level, or inside `parent`. */
	function newFolder(parent?: Folder) {
		editing = null;
		folderName = '';
		folderOrg = parent?.orgId ?? folder?.orgId ?? orgs[0]?.id ?? '';
		folderParent = parent && !parent.system ? parent.id : '';
		folderOpen = true;
	}
	function editFolder(f: Folder) {
		editing = f;
		folderName = f.name;
		folderOrg = f.orgId;
		folderParent = f.parentId ?? '';
		folderOpen = true;
	}

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				const message = (result.data as { done?: string } | undefined)?.done ?? 'Done.';
				toast.push({ title: message, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

{#snippet tree(parent: string | null, org: string, depth: number)}
	{#each children(parent, org) as f (f.id)}
		{@const nested = hasChildren(f)}
		{@const open = expanded.has(f.id)}
		<li>
			<div
				class="flex items-center rounded-md hover:bg-surface-sunken {selected === f.id
					? 'bg-surface-sunken'
					: ''}"
				style="padding-left: {depth * 1}rem"
			>
				{#if nested}
					<button
						type="button"
						class="flex size-6 shrink-0 items-center justify-center rounded text-fg-subtle hover:text-fg"
						aria-label="{open ? 'Collapse' : 'Expand'} {f.name}"
						aria-expanded={open}
						onclick={() => toggle(expanded, f.id)}
					>
						{#if open}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
					</button>
				{:else}
					<span class="size-6 shrink-0" aria-hidden="true"></span>
				{/if}
				<button
					type="button"
					class="flex min-w-0 flex-1 items-center gap-2 py-1.5 pr-2 text-left text-sm {selected ===
					f.id
						? 'font-medium text-fg'
						: 'text-fg-muted'}"
					aria-current={selected === f.id ? 'true' : undefined}
					onclick={() => (selected = f.id)}
					ondblclick={() => nested && toggle(expanded, f.id)}
				>
					{#if f.system}<Lock size={14} aria-hidden="true" />{:else}<FolderIcon
							size={14}
							aria-hidden="true"
						/>{/if}
					<span class="min-w-0 flex-1 truncate">{f.name}</span>
					<span class="text-xs text-fg-subtle">{total(f)}</span>
				</button>
			</div>
			{#if nested && open}
				<ul>{@render tree(f.id, org, depth + 1)}</ul>
			{/if}
		</li>
	{/each}
{/snippet}

{#snippet place(value: string, label: string, count: number)}
	<li>
		<button
			type="button"
			class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-surface-sunken {selected ===
			value
				? 'bg-surface-sunken font-medium text-fg'
				: 'text-fg-muted'}"
			aria-current={selected === value ? 'true' : undefined}
			onclick={() => (selected = value)}
		>
			<span class="flex-1">{label}</span>
			<span class="text-xs text-fg-subtle">{count}</span>
		</button>
	</li>
{/snippet}

<div class="flex flex-col gap-6 md:flex-row md:items-start">
	<nav aria-label="Folders" class="flex shrink-0 flex-col gap-2 md:w-60">
		<ul class="flex flex-col">
			{@render place('all', `All ${plural}`, items.length)}
			{@render place('unfiled', 'Unfiled', unfiled)}
		</ul>
		{#each treeOrgs as org (org)}
			<div>
				{#if treeOrgs.length > 1}
					<button
						type="button"
						class="flex w-full items-center gap-1 px-1 pt-2 pb-1 text-left text-xs font-medium tracking-wide text-fg-subtle uppercase hover:text-fg"
						aria-expanded={!closedOrgs.has(org)}
						onclick={() => toggle(closedOrgs, org)}
					>
						{#if closedOrgs.has(org)}<ChevronRight
								size={12}
								aria-hidden="true"
							/>{:else}<ChevronDown size={12} aria-hidden="true" />{/if}
						{orgName.get(org) ?? 'Organization'}
					</button>
				{/if}
				{#if treeOrgs.length <= 1 || !closedOrgs.has(org)}
					<ul class="flex flex-col">{@render tree(null, org, 0)}</ul>
				{/if}
			</div>
		{/each}
		{#if usedTags.length > 0}
			<div>
				<p class="px-1 pt-2 pb-1 text-xs font-medium tracking-wide text-fg-subtle uppercase">
					Tags
				</p>
				<ul class="flex flex-col" aria-label="Tags">
					{#each usedTags as { tag, count } (tag.id)}
						<li>
							<button
								type="button"
								class="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-surface-sunken {selected ===
								`tag:${tag.id}`
									? 'bg-surface-sunken'
									: ''}"
								aria-current={selected === `tag:${tag.id}` ? 'true' : undefined}
								onclick={() => (selected = `tag:${tag.id}`)}
							>
								<span class="min-w-0 flex-1 truncate">
									<Badge tone={tag.color as BadgeTone}>{tag.name}</Badge>
								</span>
								<span class="text-xs text-fg-subtle">{count}</span>
							</button>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
		{#if canWrite}
			<div>
				<Button size="sm" variant="secondary" onclick={() => newFolder()}>
					<FolderPlus size={14} /> New folder
				</Button>
			</div>
		{/if}
	</nav>

	<div class="min-w-0 flex-1">
		<Card
			title={searching
				? 'Search results (all folders)'
				: selected === 'all'
					? `All ${plural}`
					: selected === 'unfiled'
						? 'Unfiled'
						: selectedTag
							? `Tagged ${selectedTag.name}`
							: (folder?.name ?? 'Folder')}
			description={folder?.system && !searching
				? folder.parentId
					? `${capitalized(plural)} from Huxley’s built-in ${folder.name} pack. They stay here, and this folder can’t be changed.`
					: `${capitalized(plural)} from Huxley’s built-in packs, in a folder for each pack. They stay here, and this folder can’t be changed.`
				: undefined}
		>
			{#snippet actions()}
				{#if canWrite && folder && !folder.system && !searching}
					<Button size="sm" variant="ghost" onclick={() => newFolder(folder)}>
						<FolderPlus size={14} /> New subfolder
					</Button>
					<Button size="sm" variant="ghost" onclick={() => editFolder(folder)}>
						<Pencil size={14} /> Rename or move
					</Button>
					<form method="POST" action="?/deleteFolder" use:enhance={done(() => (selected = 'all'))}>
						<input type="hidden" name="id" value={folder.id} />
						<Button size="sm" variant="ghost" type="submit">
							<Trash2 size={14} /> Delete folder
						</Button>
					</form>
				{/if}
				{#if canWrite && items.length > 0}
					<Button
						size="sm"
						variant={mode === 'move' ? 'secondary' : 'ghost'}
						onclick={() => choose('move')}
					>
						{mode === 'move' ? 'Done moving' : `Move ${plural}`}
					</Button>
					{#if canTag}
						<Button
							size="sm"
							variant={mode === 'tag' ? 'secondary' : 'ghost'}
							onclick={() => choose('tag')}
						>
							{mode === 'tag' ? 'Done tagging' : `Tag ${plural}`}
						</Button>
					{/if}
				{/if}
			{/snippet}
			{#if toolbar}<div class="mb-3 flex flex-wrap items-end gap-3">{@render toolbar()}</div>{/if}
			{#if mode === 'tag'}
				<form
					method="POST"
					action="?/tag"
					class="mb-3 flex flex-wrap items-end gap-3 rounded-md border border-border p-3"
					use:enhance={done(() => {
						if (tagChoice === 'new') tagChoice = '';
					})}
				>
					{#each chosen as id (id)}<input type="hidden" name="itemId" value={id} />{/each}
					<p class="text-sm text-fg-muted">{chosen.length} chosen</p>
					<div class="w-56">
						<Field label="Tag" for="folder-tag">
							<Select
								id="folder-tag"
								name="tagId"
								bind:value={tagChoice}
								placeholder="Choose…"
								options={tagOptions}
							/>
						</Field>
					</div>
					<!-- (Not named "remove": that would hide the form's own remove().) -->
					{#if tagChoice === 'new'}
						<div class="w-48">
							<Field label="New tag name" for="folder-new-tag">
								<Input id="folder-new-tag" name="newTag" required maxlength={50} />
							</Field>
						</div>
					{/if}
					<Button
						type="submit"
						name="untag"
						value="false"
						disabled={chosen.length === 0 || !tagChoice}
					>
						Add tag
					</Button>
					<Button
						type="submit"
						variant="ghost"
						name="untag"
						value="true"
						disabled={chosen.length === 0 || !tagChoice || tagChoice === 'new'}
					>
						Remove tag
					</Button>
				</form>
			{:else if mode === 'move'}
				<form
					method="POST"
					action="?/move"
					class="mb-3 flex flex-wrap items-end gap-3 rounded-md border border-border p-3"
					use:enhance={done(() => (chosen = []))}
				>
					{#each chosen as id (id)}<input type="hidden" name="itemId" value={id} />{/each}
					<p class="text-sm text-fg-muted">
						{chosen.length} chosen{chosenOrgs.size > 1 ? ', from several organizations' : ''}
					</p>
					<div class="w-64">
						<Field label="Move to" for="folder-move-to">
							<Select
								id="folder-move-to"
								name="folderId"
								bind:value={moveTo}
								options={moveOptions}
							/>
						</Field>
					</div>
					<Button type="submit" disabled={chosen.length === 0}>Move</Button>
				</form>
			{/if}
			{#if shown.length === 0}
				<EmptyState
					title={items.length === 0 ? `No ${plural} yet` : 'Nothing here'}
					description={items.length === 0
						? emptyDescription
						: searching
							? `No ${plural.replace(/s$/, '')} matches.`
							: selectedTag
								? `No ${plural} have this tag.`
								: folder && hasChildren(folder)
									? `This folder and its subfolders have no ${plural}.`
									: `This folder has no ${plural}.`}
				>
					{#snippet icon()}{@render emptyIcon()}{/snippet}
				</EmptyState>
			{:else}
				<ul class="flex flex-col divide-y divide-border" aria-label={capitalized(plural)}>
					{#each shown as item (item.id)}
						{@const inFolder = item.folderId ? byId.get(item.folderId) : undefined}
						<li class="flex items-center gap-3 py-3 first:pt-0 last:pb-0">
							{#if choosing}
								<input
									type="checkbox"
									aria-label="Choose {item.name}"
									disabled={mode === 'move' && item.system}
									title={mode === 'move' && item.system
										? `Built-in ${plural} stay in their System folder`
										: ''}
									checked={chosen.includes(item.id)}
									onchange={(e) => {
										chosen = e.currentTarget.checked
											? [...chosen, item.id]
											: chosen.filter((c) => c !== item.id);
									}}
								/>
							{/if}
							<div class="flex min-w-0 flex-1 items-center justify-between gap-4">
								{@render row(
									item,
									inFolder && (selected === 'all' || searching || inFolder.id !== selected)
										? path(inFolder)
										: undefined
								)}
							</div>
							{#if tagsOf[item.id]?.length}
								<ul
									class="flex shrink-0 flex-wrap justify-end gap-1"
									aria-label="Tags of {item.name}"
								>
									{#each tagsOf[item.id] as tag (tag.id)}
										<li><Badge tone={tag.color as BadgeTone}>{tag.name}</Badge></li>
									{/each}
								</ul>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	</div>
</div>

<Dialog
	bind:open={folderOpen}
	title={editing
		? `Rename or move ${editing.name}`
		: folderParent
			? `New folder in ${byId.get(folderParent)?.name ?? 'folder'}`
			: 'New folder'}
>
	<form
		method="POST"
		action={editing ? '?/updateFolder' : '?/createFolder'}
		class="flex flex-col gap-4"
		use:enhance={done(() => {
			folderOpen = false;
			reveal(folderParent || undefined);
		})}
	>
		{#if editing}<input type="hidden" name="id" value={editing.id} />{/if}
		<Field label="Folder name" for="folder-name">
			<Input id="folder-name" name="folderName" bind:value={folderName} required maxlength={100} />
		</Field>
		{#if !editing && orgs.length > 1}
			<Field label="Organization" for="folder-org">
				<Select
					id="folder-org"
					name="orgId"
					options={orgOptions}
					bind:value={folderOrg}
					onchange={() => (folderParent = '')}
				/>
			</Field>
		{:else if !editing}
			<input type="hidden" name="orgId" value={folderOrg} />
		{/if}
		<Field label="Inside" for="folder-parent">
			<Select
				id="folder-parent"
				name="parentId"
				options={parentOptions}
				bind:value={folderParent}
			/>
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (folderOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>
