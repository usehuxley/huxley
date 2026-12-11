<!--
	The engine's list pages (workflows first): a folder's contents as a table,
	with folders as rows above the items, a breadcrumb back up, search and
	filters, a Folders / Flat list toggle, and (for people who may change
	them) selecting items to move or tag together, "+ Tag" on each row, and
	dragging items onto a folder row or the breadcrumb to file them. Each
	row ends in a ⋮ menu: open it (here or in a new tab), copy its link,
	move, tag, add to an engine project, and archive or restore it where the
	page allows.

	With `projects`, a virtual Projects folder (after the System folder)
	opens onto a row per engine project, each listing its items wherever
	they're filed (`?project=`; see ./projects.ts). Projects come from
	`loadProjects` and the `setProject` action from `projectActions`
	(#lib/server/projects.ts).

	The folder shown is in the address (`?folder=`); searching or filtering
	lists every match below it, with where each one is. The page gives its
	own columns (`columns` and `cells`), filters, summary line and buttons.
	Its actions come from `folderActions` (#lib/server/folders.ts), and
	`archiveActions` (#lib/server/archive.ts) when it passes `archiving`.
-->
<script lang="ts" module>
	/** A column after the name: its heading, and how it's aligned. */
	export type Column = { label: string; title?: string; align?: 'right' };
</script>

<script lang="ts" generics="T extends FolderItem">
	import type { Snippet } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import { DropdownMenu } from 'bits-ui';
	import { applyAction, deserialize } from '$app/forms';
	import { goto, invalidateAll } from '$app/navigation';
	import { page } from '$app/state';
	import {
		Button,
		Dialog,
		Drawer,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		Select,
		toast
	} from '@usehuxley/ui';
	import {
		Archive,
		ArchiveRestore,
		ChevronRight,
		EllipsisVertical,
		ExternalLink,
		Folder as FolderIcon,
		FolderInput,
		FolderKanban,
		FolderMinus,
		FolderPlus,
		Link,
		Lock,
		Pencil,
		Search,
		SquareArrowOutUpRight,
		Tag as TagIcon,
		Trash2
	} from '@lucide/svelte';
	import type { components } from '@usehuxley/api-client';
	import type { FolderItem } from './types.ts';
	import TagChip from './TagChip.svelte';
	import { TAG_TONES } from './tags.ts';
	import {
		ALL_PROJECTS,
		PROJECT_PARAM,
		inProjects,
		projectChoices,
		projectRows,
		projectTrail,
		projectUrl,
		projectView,
		shownIn,
		type ProjectRef
	} from './projects.ts';
	import { keyFromName } from '#lib/workflows/yaml.ts';

	type Folder = components['schemas']['Folder'];
	type Tag = components['schemas']['Tag'];
	type ItemTag = components['schemas']['ItemTag'];

	interface Props {
		/** e.g. `{ one: 'workflow', many: 'workflows' }` */
		noun: { one: string; many: string };
		items: T[];
		folders: Folder[];
		orgs: { id: string; name: string }[];
		/** May change items and folders. */
		canWrite: boolean;
		/** May make new tags (`tag:manage`). */
		canManageTags?: boolean;
		/** Engine projects, for the virtual Projects folder (none: no such folder). */
		projects?: ProjectRef[];
		/** May add items to projects and make projects (`engine_project:manage`). */
		canManageProjects?: boolean;
		tagging?: { tags: Tag[]; itemTags: ItemTag[] };
		/** Where an item opens. */
		href: (item: T) => string;
		/** What search looks through, besides the name and tags. */
		searchText?: (item: T) => string;
		/** The page's own filters (shown after Tags), and whether any is set. */
		filters?: Snippet;
		filtering?: boolean;
		matches?: (item: T) => boolean;
		onClearFilters?: () => void;
		/** The page's columns after the name, and an item's cells for them. */
		columns: Column[];
		cells: Snippet<[T]>;
		/** After an item's name, e.g. an "Archived" chip. */
		badges?: Snippet<[T]>;
		/** Shown dimmed, e.g. archived. */
		muted?: (item: T) => boolean;
		/**
		 * Archive and Restore in each row's menu, through the page's `archive`
		 * and `restore` actions: whether the person may, whether an item is
		 * archived, and what archiving one does (for the confirmation).
		 */
		archiving?: { can: boolean; archived: (item: T) => boolean; consequence: string };
		/** The line under the title, for the items in the folder and below it. */
		summary: Snippet<[T[]]>;
		/** Buttons by the title, e.g. "New workflow". */
		actions?: Snippet;
		/** More buttons in the bar shown while items are selected. */
		bulk?: Snippet<[T[]]>;
		/** When there are none at all. */
		emptyIcon: Snippet;
		emptyDescription: string;
	}

	let {
		noun,
		items,
		folders,
		orgs,
		canWrite,
		canManageTags = false,
		projects,
		canManageProjects = false,
		tagging,
		href,
		searchText = () => '',
		filters,
		filtering = false,
		matches = () => true,
		onClearFilters,
		columns,
		cells,
		badges,
		muted = () => false,
		archiving,
		summary,
		actions,
		bulk,
		emptyIcon,
		emptyDescription
	}: Props = $props();

	const Title = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);
	let orgName = $derived(new Map(orgs.map((o) => [o.id, o.name])));

	// ---------- folders ----------
	let byId = $derived(new Map(folders.map((f) => [f.id, f])));
	// The virtual Projects folder: while in it, no real folder is current.
	let projectList = $derived(projects ?? []);
	let projectById = $derived(new Map(projectList.map((p) => [p.id, p])));
	let view = $derived(projectView(page.url.searchParams.get(PROJECT_PARAM), projectList));
	let virtual = $derived(!!projects && inProjects(view));
	let current = $derived(virtual ? undefined : byId.get(page.url.searchParams.get('folder') ?? ''));
	let manyOrgs = $derived(new Set(folders.map((f) => f.orgId)).size > 1);
	const kids = (parent: string | null) =>
		folders
			.filter((f) => (f.parentId ?? null) === parent)
			.sort((a, b) => Number(b.system) - Number(a.system) || a.name.localeCompare(b.name));
	/** A folder and every folder below it. */
	let within = $derived.by(() => {
		const collect = (id: string, into: Set<string>): Set<string> => {
			if (into.has(id)) return into;
			into.add(id);
			for (const f of folders) if (f.parentId === id) collect(f.id, into);
			return into;
		};
		return new Map(folders.map((f) => [f.id, collect(f.id, new Set())]));
	});
	function trail(f: Folder | undefined): Folder[] {
		const out: Folder[] = [];
		for (let at = f; at; at = at.parentId ? byId.get(at.parentId) : undefined) out.unshift(at);
		return out;
	}
	const pathOf = (f: Folder) =>
		trail(f)
			.map((x) => x.name)
			.join(' / ');
	const inside = (item: T, f: Folder | undefined) =>
		!f || (!!item.folderId && !!within.get(f.id)?.has(item.folderId));
	const countIn = (f: Folder) => items.filter((i) => inside(i, f)).length;

	function open(folder: Folder | undefined) {
		selected.clear();
		const url = new URL(page.url.href);
		url.searchParams.delete(PROJECT_PARAM);
		if (folder) url.searchParams.set('folder', folder.id);
		else url.searchParams.delete('folder');
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, another folder
		void goto(url);
	}
	/** Opens the Projects folder (`ALL_PROJECTS`) or one project. */
	function openProject(param: string) {
		selected.clear();
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, a project
		void goto(projectUrl(page.url, param));
	}

	// ---------- tags ----------
	let tags = $derived(tagging?.tags ?? []);
	let tagById = $derived(new Map(tags.map((t) => [t.id, t])));
	let tagsOf = $derived.by(() => {
		const of: Record<string, Tag[]> = {};
		for (const { itemId, tagId } of tagging?.itemTags ?? []) {
			const tag = tagById.get(tagId);
			if (tag) (of[itemId] ??= []).push(tag);
		}
		for (const list of Object.values(of)) list.sort((a, b) => a.name.localeCompare(b.name));
		return of;
	});
	let tagFilter: string[] = $state([]);
	let tagOptions = $derived(
		tags
			.map((t) => ({
				value: t.id,
				label: t.name,
				count: items.filter((i) => tagsOf[i.id]?.some((x) => x.id === t.id)).length
			}))
			.sort((a, b) => a.label.localeCompare(b.label))
	);

	// ---------- search, filters and layout ----------
	let query = $state('');
	let anyFilter = $derived(query.trim() !== '' || tagFilter.length > 0 || filtering);
	const modeKey = $derived(`huxley:list-mode:${noun.many}`);
	let mode = $state<'folders' | 'list'>('folders');
	$effect(() => {
		try {
			if (localStorage.getItem(modeKey) === 'list') mode = 'list';
		} catch {
			// Storage is unavailable: folders.
		}
	});
	function setMode(next: 'folders' | 'list') {
		mode = next;
		try {
			localStorage.setItem(modeKey, next);
		} catch {
			// Not remembered.
		}
	}
	function clearFilters() {
		query = '';
		tagFilter = [];
		onClearFilters?.();
	}
	function found(item: T): boolean {
		const q = query.trim().toLowerCase();
		if (q) {
			const text = [item.name, ...(tagsOf[item.id] ?? []).map((t) => t.name), searchText(item)]
				.join(' ')
				.toLowerCase();
			if (!text.includes(q)) return false;
		}
		if (tagFilter.length && !tagsOf[item.id]?.some((t) => tagFilter.includes(t.id))) return false;
		return matches(item);
	}

	// In a project, its items are listed wherever they're filed.
	let flat = $derived(mode === 'list' || anyFilter || (virtual && view.at !== 'all'));
	let scope = $derived(items.filter((i) => (virtual ? shownIn(i, view) : inside(i, current))));
	let subfolders = $derived(flat || virtual ? [] : kids(current?.id ?? null));
	let pinned = $derived(subfolders.filter((f) => f.system).length);
	/** The Projects folder's row, at the top level. */
	let projectsRow = $derived(!flat && !virtual && !current && projectList.length > 0);
	let projectCount = $derived(
		items.filter((i) => i.projectId && projectById.has(i.projectId)).length
	);
	/** The projects' rows, in the Projects folder. */
	let projectSubrows = $derived(
		virtual && view.at === 'all' && !anyFilter ? projectRows(items, projectList) : []
	);
	let shown = $derived(
		(flat
			? scope.filter(found)
			: virtual
				? []
				: items.filter((i) => (i.folderId ?? null) === (current?.id ?? null))
		).toSorted((a, b) => a.name.localeCompare(b.name))
	);

	// ---------- selecting ----------
	let selected = new SvelteSet<string>();
	let chosen = $derived(items.filter((i) => selected.has(i.id)));
	let allShown = $derived(shown.length > 0 && shown.every((i) => selected.has(i.id)));
	function toggleAll() {
		if (allShown) selected.clear();
		else for (const i of shown) selected.add(i.id);
	}

	// ---------- changing things ----------
	/** Runs one of the page's actions; tells how it went. */
	async function act(action: string, fields: [string, string][]): Promise<boolean> {
		const body = new FormData();
		for (const [k, v] of fields) body.append(k, v);
		const response = await fetch(`${page.url.pathname}?/${action}`, {
			method: 'POST',
			body,
			headers: { 'x-sveltekit-action': 'true' }
		});
		const result = deserialize(await response.text());
		if (result.type === 'success') {
			const done = (result.data as { done?: string } | undefined)?.done;
			if (done) toast.push({ title: done, tone: 'success' });
			await invalidateAll();
			return true;
		}
		if (result.type === 'failure') {
			const message = (result.data as { message?: string } | undefined)?.message;
			toast.push({ title: message ?? 'Something went wrong.', tone: 'danger' });
		} else {
			await applyAction(result);
		}
		return false;
	}

	/** Files items into a folder (none: no folder). Built-in ones stay put. */
	async function move(ids: string[], folder: Folder | undefined) {
		if (folder?.system) {
			toast.push({ title: `The System folder only holds built-in ${noun.many}.`, tone: 'danger' });
			return;
		}
		const movable = items.filter((i) => ids.includes(i.id) && !i.system);
		if (!movable.length) {
			toast.push({ title: `Built-in ${noun.many} stay in their System folder.`, tone: 'danger' });
			return;
		}
		if (folder && movable.some((i) => i.orgId !== folder.orgId)) {
			toast.push({
				title: `${folder.name} belongs to ${orgName.get(folder.orgId) ?? 'another organization'}: only its ${noun.many} go in it.`,
				tone: 'danger'
			});
			return;
		}
		const ok = await act('move', [
			...movable.map((i): [string, string] => ['itemId', i.id]),
			['folderId', folder?.id ?? '']
		]);
		if (ok) {
			selected.clear();
			moving = false;
		}
	}

	// Dragging rows onto a folder row or a breadcrumb.
	let dragging: string[] | null = $state(null);
	let dropOn: string | null = $state(null);
	function dragStart(e: DragEvent, item: T) {
		dragging = selected.has(item.id) ? [...selected] : [item.id];
		e.dataTransfer?.setData('text/plain', dragging.join(','));
		if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
	}
	function dragOver(e: DragEvent, target: string) {
		if (!dragging) return;
		e.preventDefault();
		dropOn = target;
	}
	function drop(e: DragEvent, folder: Folder | undefined) {
		if (!dragging) return;
		e.preventDefault();
		const ids = dragging;
		dragging = null;
		dropOn = null;
		void move(ids, folder);
	}
	function dragEnd() {
		dragging = null;
		dropOn = null;
	}

	// The Move drawer.
	let moving = $state(false);
	let moveTargets: string[] = $state([]);
	let moveOrgs = $derived(
		new Set(items.filter((i) => moveTargets.includes(i.id)).map((i) => i.orgId))
	);
	let moveChoices = $derived.by(() => {
		const out: { folder: Folder; depth: number }[] = [];
		const walk = (parent: string | null, depth: number) => {
			for (const f of kids(parent)) {
				if (f.system) continue;
				if (moveOrgs.size === 1 && !moveOrgs.has(f.orgId)) continue;
				if (moveOrgs.size > 1) continue;
				out.push({ folder: f, depth });
				walk(f.id, depth + 1);
			}
		};
		walk(null, 0);
		return out;
	});
	const isCurrent = (id: string | null) =>
		moveTargets.every((t) => (items.find((i) => i.id === t)?.folderId ?? null) === id);
	function startMove(ids: string[]) {
		moveTargets = ids;
		moving = true;
	}

	// The Tags drawer.
	let tagging_ = $state(false);
	let tagTargets: string[] = $state([]);
	let newTag = $state('');
	const holding = (tagId: string) =>
		tagTargets.filter((id) => tagsOf[id]?.some((t) => t.id === tagId)).length;
	function startTags(ids: string[]) {
		tagTargets = ids;
		newTag = '';
		tagging_ = true;
	}
	async function toggleTag(tagId: string) {
		const all = holding(tagId) === tagTargets.length;
		await act('tag', [
			...tagTargets.map((id): [string, string] => ['itemId', id]),
			['tagId', tagId],
			['untag', all ? 'true' : 'false']
		]);
	}
	async function addNewTag() {
		const name = newTag.trim();
		if (!name) return;
		const existing = tags.find((t) => t.name.toLowerCase() === name.toLowerCase());
		const ok = await act('tag', [
			...tagTargets.map((id): [string, string] => ['itemId', id]),
			...(existing
				? ([['tagId', existing.id]] as [string, string][])
				: ([
						['tagId', 'new'],
						['newTag', name],
						['newTagColor', TAG_TONES[tags.length % TAG_TONES.length]]
					] as [string, string][]))
		]);
		if (ok) newTag = '';
	}
	// The Add to Project drawer.
	let projecting = $state(false);
	let projectTargets: string[] = $state([]);
	let newProject = $state(false);
	let projectName = $state('');
	let projectKey = $state('');
	let keyEdited = $state(false);
	let projectFor = $derived(
		projectChoices(
			items.filter((i) => projectTargets.includes(i.id)),
			projectList
		)
	);
	const inProject = (id: string) =>
		projectTargets.every((t) => items.find((i) => i.id === t)?.projectId === id);
	function startProject(ids: string[]) {
		const joinable = items.filter((i) => ids.includes(i.id) && !i.system).map((i) => i.id);
		if (!joinable.length) {
			toast.push({ title: `Built-in ${noun.many} can’t join projects.`, tone: 'danger' });
			return;
		}
		projectTargets = joinable;
		newProject = projectList.length === 0;
		projectName = '';
		projectKey = '';
		keyEdited = false;
		projecting = true;
	}
	async function setProject(ids: string[], projectId: string) {
		const ok = await act('setProject', [
			...ids.map((id): [string, string] => ['itemId', id]),
			['projectId', projectId]
		]);
		if (ok) {
			selected.clear();
			projecting = false;
		}
	}
	async function createProject() {
		const name = projectName.trim();
		if (!name || !projectFor.orgId) return;
		const ok = await act('setProject', [
			...projectTargets.map((id): [string, string] => ['itemId', id]),
			['projectId', 'new'],
			['projectName', name],
			['projectKey', projectKey.trim() || keyFromName(name)],
			['orgId', projectFor.orgId]
		]);
		if (ok) {
			selected.clear();
			projecting = false;
		}
	}
	function removeFromProject(ids: string[]) {
		const members = items.filter((i) => ids.includes(i.id) && i.projectId).map((i) => i.id);
		if (members.length) void setProject(members, '');
	}

	let targetLabel = (ids: string[]) =>
		ids.length === 1
			? (items.find((i) => i.id === ids[0])?.name ?? '')
			: `${ids.length} ${noun.many}`;

	// New folder, inline as the first row.
	let creating = $state(false);
	let newName = $state('');
	let newOrg = $state('');
	async function createFolder() {
		const name = newName.trim();
		if (!name) return;
		const orgId = current?.orgId ?? (newOrg || orgs[0]?.id || '');
		const ok = await act('createFolder', [
			['folderName', name],
			['orgId', orgId],
			['parentId', current && !current.system ? current.id : '']
		]);
		if (ok) {
			creating = false;
			newName = '';
		}
	}
	function startCreating() {
		creating = true;
		newName = '';
		newOrg = orgs[0]?.id ?? '';
	}

	// Renaming, moving and deleting the folder shown.
	let editing = $state(false);
	let editName = $state('');
	let editParent = $state('');
	let parentOptions = $derived(
		current
			? [
					{ value: '', label: 'Top level' },
					...folders
						.filter(
							(f) => !f.system && f.orgId === current.orgId && !within.get(current.id)?.has(f.id)
						)
						.map((f) => ({ value: f.id, label: pathOf(f) }))
				]
			: []
	);
	function startEditing() {
		if (!current) return;
		editName = current.name;
		editParent = current.parentId ?? '';
		editing = true;
	}
	async function saveFolder() {
		if (!current) return;
		const ok = await act('updateFolder', [
			['id', current.id],
			['folderName', editName.trim()],
			['parentId', editParent]
		]);
		if (ok) editing = false;
	}
	async function deleteFolder() {
		if (!current) return;
		if (!confirm(`Delete ${current.name}? What's in it moves up a level.`)) return;
		const parent = current.parentId ? byId.get(current.parentId) : undefined;
		if (await act('deleteFolder', [['id', current.id]])) open(parent);
	}

	// The row menu.
	const MENU_ITEM =
		'flex cursor-default items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] outline-none data-highlighted:bg-surface-sunken';
	async function copyLink(item: T) {
		try {
			await navigator.clipboard.writeText(new URL(href(item), page.url.origin).href);
			toast.push({ title: 'Link copied.', tone: 'success' });
		} catch {
			toast.push({ title: 'Could not copy the link.', tone: 'danger' });
		}
	}
	async function archive(item: T) {
		if (!archiving) return;
		if (archiving.archived(item)) {
			await act('restore', [['itemId', item.id]]);
			return;
		}
		if (!confirm(`Archive ${item.name}? ${archiving.consequence}`)) return;
		await act('archive', [['itemId', item.id]]);
	}

	function rowClick(e: MouseEvent, item: T) {
		const target = e.target as HTMLElement;
		if (target.closest('a, button, input, label')) return;
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- href() is resolved by the page
		void goto(href(item));
	}
</script>

{#snippet folderRow(f: Folder)}
	{@const n = countIn(f)}
	{@const k = kids(f.id).length}
	<tr
		class="cursor-pointer border-b border-border hover:bg-surface-sunken {dropOn === f.id
			? 'bg-accent-soft shadow-[inset_3px_0_0_var(--color-accent)]'
			: ''}"
		onclick={() => open(f)}
		ondragover={(e) => !f.system && dragOver(e, f.id)}
		ondragleave={() => (dropOn = null)}
		ondrop={(e) => drop(e, f)}
	>
		<td></td>
		<td colspan={columns.length + 2} class="h-[46px] px-2.5">
			<button
				type="button"
				class="flex w-full items-center gap-2.5 text-left"
				onclick={() => open(f)}
			>
				{#if f.system}
					<Lock size={18} class="text-fg-subtle" aria-hidden="true" />
				{:else}
					<FolderIcon size={18} class="text-warning" aria-hidden="true" />
				{/if}
				<b class="font-bold text-fg">{f.name}</b>
				<small class="text-[12.5px] text-fg-subtle">
					{n}
					{n === 1 ? noun.one : noun.many}{k ? ` · ${k} folder${k === 1 ? '' : 's'}` : ''}{manyOrgs
						? ` · ${orgName.get(f.orgId) ?? ''}`
						: ''}
				</small>
				<ChevronRight size={15} class="ml-auto text-fg-subtle" aria-hidden="true" />
			</button>
		</td>
	</tr>
{/snippet}

{#snippet tagChips(item: T)}
	{#each tagsOf[item.id] ?? [] as tag (tag.id)}
		<TagChip
			name={tag.name}
			tone={tag.color}
			title="Show only {tag.name}"
			onclick={() => (tagFilter = [tag.id])}
		/>
	{/each}
{/snippet}

{#snippet rowMenu(item: T)}
	{@const canArchive = archiving?.can && !item.system}
	<DropdownMenu.Root>
		<DropdownMenu.Trigger
			class="grid size-8 place-items-center rounded-control text-fg-subtle hover:bg-surface hover:text-fg data-[state=open]:bg-surface data-[state=open]:text-fg"
			aria-label="Actions for {item.name}"
		>
			<EllipsisVertical size={16} />
		</DropdownMenu.Trigger>
		<DropdownMenu.Portal>
			<DropdownMenu.Content
				align="end"
				sideOffset={4}
				class="z-50 flex min-w-48 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay outline-none"
				aria-label="Actions for {item.name}"
			>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg">
					{#snippet child({ props })}
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- href() is resolved by the page -->
						<a {...props} href={href(item)}>
							<SquareArrowOutUpRight size={15} class="text-fg-subtle" /> Open
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg">
					{#snippet child({ props })}
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- href() is resolved by the page -->
						<a {...props} href={href(item)} target="_blank" rel="noopener">
							<ExternalLink size={15} class="text-fg-subtle" /> Open in new tab
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => copyLink(item)}>
					<Link size={15} class="text-fg-subtle" /> Copy link
				</DropdownMenu.Item>
				{#if canWrite && (!item.system || tagging)}
					<DropdownMenu.Separator class="my-1 h-px bg-border" />
					{#if !item.system}
						<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => startMove([item.id])}>
							<FolderInput size={15} class="text-fg-subtle" /> Move to…
						</DropdownMenu.Item>
					{/if}
					{#if tagging}
						<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => startTags([item.id])}>
							<TagIcon size={15} class="text-fg-subtle" /> Tags…
						</DropdownMenu.Item>
					{/if}
					{#if projects && canManageProjects && !item.system}
						<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => startProject([item.id])}>
							<FolderKanban size={15} class="text-fg-subtle" /> Add to Project…
						</DropdownMenu.Item>
						{#if item.projectId}
							<DropdownMenu.Item
								class="{MENU_ITEM} text-fg"
								onSelect={() => removeFromProject([item.id])}
							>
								<FolderMinus size={15} class="text-fg-subtle" /> Remove from Project
							</DropdownMenu.Item>
						{/if}
					{/if}
				{/if}
				{#if canArchive && archiving}
					<DropdownMenu.Separator class="my-1 h-px bg-border" />
					{#if archiving.archived(item)}
						<DropdownMenu.Item class="{MENU_ITEM} text-fg" onSelect={() => archive(item)}>
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						</DropdownMenu.Item>
					{:else}
						<DropdownMenu.Item class="{MENU_ITEM} text-danger" onSelect={() => archive(item)}>
							<Archive size={15} /> Archive…
						</DropdownMenu.Item>
					{/if}
				{/if}
			</DropdownMenu.Content>
		</DropdownMenu.Portal>
	</DropdownMenu.Root>
{/snippet}

<div class="flex flex-col">
	<!-- Title, breadcrumb and summary. -->
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			{#if virtual}
				<nav
					class="mb-1 flex flex-wrap items-center gap-0.5 text-[13px] text-fg-subtle"
					aria-label="Folders"
				>
					<button
						type="button"
						class="rounded px-1.5 py-0.5 font-semibold hover:bg-surface-sunken hover:text-accent"
						onclick={() => open(undefined)}
					>
						All {noun.many}
					</button>
					{#each projectTrail(view).slice(0, -1) as crumb (crumb.param)}
						<ChevronRight size={13} aria-hidden="true" />
						<button
							type="button"
							class="rounded px-1.5 py-0.5 font-semibold hover:bg-surface-sunken hover:text-accent"
							onclick={() => crumb.param && openProject(crumb.param)}
						>
							{crumb.label}
						</button>
					{/each}
					<ChevronRight size={13} aria-hidden="true" />
				</nav>
			{:else if current}
				<nav
					class="mb-1 flex flex-wrap items-center gap-0.5 text-[13px] text-fg-subtle"
					aria-label="Folders"
				>
					<button
						type="button"
						class="rounded px-1.5 py-0.5 font-semibold hover:bg-surface-sunken hover:text-accent {dropOn ===
						'root'
							? 'bg-accent-soft outline-2 outline-accent outline-dashed'
							: ''}"
						onclick={() => open(undefined)}
						ondragover={(e) => dragOver(e, 'root')}
						ondragleave={() => (dropOn = null)}
						ondrop={(e) => drop(e, undefined)}
					>
						All {noun.many}
					</button>
					{#each trail(current).slice(0, -1) as f (f.id)}
						<ChevronRight size={13} aria-hidden="true" />
						<button
							type="button"
							class="rounded px-1.5 py-0.5 font-semibold hover:bg-surface-sunken hover:text-accent {dropOn ===
							f.id
								? 'bg-accent-soft outline-2 outline-accent outline-dashed'
								: ''}"
							onclick={() => open(f)}
							ondragover={(e) => !f.system && dragOver(e, f.id)}
							ondragleave={() => (dropOn = null)}
							ondrop={(e) => drop(e, f)}
						>
							{f.name}
						</button>
					{/each}
					<ChevronRight size={13} aria-hidden="true" />
				</nav>
			{/if}
			<h1
				class="flex items-center gap-2 text-[26px] leading-tight font-extrabold tracking-tight text-fg"
			>
				{#if current?.system}<Lock size={20} class="text-fg-subtle" aria-hidden="true" />{/if}
				{#if virtual}<FolderKanban size={20} class="text-fg-subtle" aria-hidden="true" />{/if}
				{virtual
					? (projectTrail(view).at(-1)?.label ?? 'Projects')
					: (current?.name ?? Title(noun.many))}
			</h1>
			<div class="mt-1 text-[13.5px] text-fg-subtle">
				{@render summary(scope)}
				{#if current && manyOrgs}· {orgName.get(current.orgId)}{/if}
			</div>
			{#if virtual}
				<p class="mt-1 text-[13px] text-fg-muted">
					{view.at === 'all'
						? `Engine projects group ${noun.many} and other items you work on together. Each ${noun.one} stays in its own folder too.`
						: `${Title(noun.many)} in this project, wherever they’re filed.`}
				</p>
			{/if}
			{#if current?.system}
				<p class="mt-1 text-[13px] text-fg-muted">
					{current.parentId
						? `${Title(noun.many)} from Huxley’s built-in ${current.name} pack. They stay here, and this folder can’t be changed.`
						: `${Title(noun.many)} from Huxley’s built-in packs, in a folder for each pack. They stay here, and this folder can’t be changed.`}
				</p>
			{/if}
		</div>
		<div class="ml-auto flex flex-wrap items-center gap-2">
			{#if canWrite && current && !current.system && !virtual}
				<Button size="sm" variant="ghost" onclick={startEditing}>
					<Pencil size={14} /> Rename or move
				</Button>
				<Button size="sm" variant="ghost" onclick={deleteFolder}>
					<Trash2 size={14} /> Delete folder
				</Button>
			{/if}
			{#if canWrite && !current?.system && !virtual}
				<Button onclick={startCreating}><FolderPlus size={15} /> New folder</Button>
			{/if}
			{@render actions?.()}
		</div>
	</div>

	<!-- Search, filters and layout. -->
	<div class="mb-2.5 flex flex-wrap items-center gap-2">
		<label
			class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search {noun.many}"
				aria-label="Search {noun.many}"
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
		{@render filters?.()}
		{#if anyFilter}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear filters
			</button>
		{/if}
		<div
			class="ml-auto inline-flex overflow-hidden rounded-control border border-border-strong"
			role="group"
			aria-label="Layout"
		>
			{#each [['folders', 'Folders'], ['list', 'Flat list']] as [value, label] (value)}
				<button
					type="button"
					class="px-2.5 py-1 text-[12.5px] font-semibold {mode === value
						? 'bg-fg text-surface'
						: 'text-fg-subtle hover:text-fg'}"
					aria-pressed={mode === value}
					onclick={() => setMode(value as 'folders' | 'list')}
				>
					{label}
				</button>
			{/each}
		</div>
	</div>
	{#if anyFilter}
		<p class="mb-2.5 text-[12.5px] text-fg-subtle">
			{shown.length}
			{shown.length === 1 ? 'match' : 'matches'} across {virtual
				? (projectTrail(view).at(-1)?.label ?? 'Projects')
				: current
					? `${current.name} and its subfolders`
					: 'all folders'}.
		</p>
	{/if}

	{#if items.length === 0 && folders.length === 0 && !creating && !virtual}
		<div class="rounded-card border border-border bg-surface">
			<EmptyState title="No {noun.many} yet" description={emptyDescription}>
				{#snippet icon()}{@render emptyIcon()}{/snippet}
			</EmptyState>
		</div>
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full min-w-[980px] border-collapse text-sm" aria-label={Title(noun.many)}>
				<thead>
					<tr>
						<th class="w-[30px] border-b border-border px-2.5 py-2 text-left">
							{#if canWrite && shown.length}
								<input
									type="checkbox"
									class="size-4 accent-accent"
									aria-label="Select all {noun.many}"
									checked={allShown}
									onchange={toggleAll}
								/>
							{/if}
						</th>
						<th
							class="border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
						>
							{Title(noun.one)}
						</th>
						{#each columns as c (c.label)}
							<th
								class="border-b border-border px-2.5 py-2 text-xs font-bold whitespace-nowrap text-fg-subtle {c.align ===
								'right'
									? 'text-right'
									: 'text-left'}"
								title={c.title}
							>
								{c.label}
							</th>
						{/each}
						<th class="w-10 border-b border-border px-1.5 py-2">
							<span class="sr-only">Actions</span>
						</th>
					</tr>
				</thead>
				<tbody>
					{#if creating}
						<tr class="border-b border-border">
							<td></td>
							<td colspan={columns.length + 2} class="h-[46px] px-2.5">
								<form
									class="flex flex-wrap items-center gap-2.5"
									onsubmit={(e) => {
										e.preventDefault();
										void createFolder();
									}}
								>
									<FolderIcon size={18} class="text-warning" aria-hidden="true" />
									<!-- svelte-ignore a11y_autofocus -->
									<input
										class="h-[30px] w-64 rounded-control border border-accent bg-surface px-2 font-semibold outline-none"
										placeholder="Folder name"
										aria-label="New folder name"
										autocomplete="off"
										maxlength={100}
										autofocus
										bind:value={newName}
										onkeydown={(e) => e.key === 'Escape' && (creating = false)}
									/>
									{#if !current && orgs.length > 1}
										<div class="w-56">
											<Select
												aria-label="Organization"
												options={orgs.map((o) => ({ value: o.id, label: o.name }))}
												bind:value={newOrg}
											/>
										</div>
									{/if}
									<Button size="sm" variant="primary" type="submit">Create</Button>
									<Button size="sm" onclick={() => (creating = false)}>Cancel</Button>
									<small class="text-[12.5px] text-fg-subtle">
										in {current?.name ?? `All ${noun.many}`}
									</small>
								</form>
							</td>
						</tr>
					{/if}
					{#each subfolders.slice(0, pinned) as f (f.id)}
						{@render folderRow(f)}
					{/each}
					{#if projectsRow}
						<tr
							class="cursor-pointer border-b border-border hover:bg-surface-sunken"
							onclick={() => openProject(ALL_PROJECTS)}
						>
							<td></td>
							<td colspan={columns.length + 2} class="h-[46px] px-2.5">
								<button
									type="button"
									class="flex w-full items-center gap-2.5 text-left"
									onclick={() => openProject(ALL_PROJECTS)}
								>
									<FolderKanban size={18} class="text-accent" aria-hidden="true" />
									<b class="font-bold text-fg">Projects</b>
									<small class="text-[12.5px] text-fg-subtle">
										{projectList.length}
										{projectList.length === 1 ? 'project' : 'projects'} · {projectCount}
										{projectCount === 1 ? noun.one : noun.many}
									</small>
									<ChevronRight size={15} class="ml-auto text-fg-subtle" aria-hidden="true" />
								</button>
							</td>
						</tr>
					{/if}
					{#each subfolders.slice(pinned) as f (f.id)}
						{@render folderRow(f)}
					{/each}
					{#each projectSubrows as { project, count } (project.id)}
						<tr
							class="cursor-pointer border-b border-border hover:bg-surface-sunken"
							onclick={() => openProject(project.id)}
						>
							<td></td>
							<td colspan={columns.length + 2} class="h-[46px] px-2.5">
								<button
									type="button"
									class="flex w-full items-center gap-2.5 text-left"
									onclick={() => openProject(project.id)}
								>
									<FolderKanban size={18} class="text-accent" aria-hidden="true" />
									<b class="font-bold text-fg">{project.name}</b>
									<small class="text-[12.5px] text-fg-subtle">
										{count}
										{count === 1 ? noun.one : noun.many}{manyOrgs && project.orgId
											? ` · ${orgName.get(project.orgId) ?? ''}`
											: ''}
									</small>
									<ChevronRight size={15} class="ml-auto text-fg-subtle" aria-hidden="true" />
								</button>
							</td>
						</tr>
					{/each}
					{#each shown as item (item.id)}
						{@const where = item.folderId ? byId.get(item.folderId) : undefined}
						<tr
							class="group cursor-pointer border-b border-border last:border-b-0 hover:bg-surface-sunken {selected.has(
								item.id
							)
								? 'bg-accent-soft'
								: ''}"
							draggable={canWrite && !item.system && !virtual}
							ondragstart={(e) => dragStart(e, item)}
							ondragend={dragEnd}
							onclick={(e) => rowClick(e, item)}
						>
							<td class="w-[30px] px-2.5">
								{#if canWrite}
									<input
										type="checkbox"
										class="size-4 accent-accent"
										aria-label="Select {item.name}"
										checked={selected.has(item.id)}
										onchange={() =>
											selected.has(item.id) ? selected.delete(item.id) : selected.add(item.id)}
									/>
								{/if}
							</td>
							<td class="h-[58px] px-2.5 py-1.5">
								<div class="flex items-center gap-2">
									<!-- eslint-disable svelte/no-navigation-without-resolve -- href() is resolved by the page -->
									<a
										href={href(item)}
										class="font-bold hover:underline {muted(item) ? 'text-fg-subtle' : 'text-fg'}"
									>
										{item.name}
									</a>
									<!-- eslint-enable svelte/no-navigation-without-resolve -->
									{@render badges?.(item)}
								</div>
								<div class="mt-1 flex flex-wrap items-center gap-1.5">
									{#if flat}
										<span class="mr-1 inline-flex items-center gap-1 text-xs text-fg-subtle">
											<FolderIcon size={13} aria-hidden="true" />
											{where ? pathOf(where) : 'No folder'}
										</span>
									{/if}
									{#if item.projectId && projectById.get(item.projectId)}
										{@const project = projectById.get(item.projectId)!}
										<button
											type="button"
											class="inline-flex h-5 items-center gap-1 rounded-full bg-accent-soft px-[7px] text-[11.5px] font-semibold whitespace-nowrap text-accent hover:underline"
											title="Show project {project.name}"
											onclick={() => openProject(project.id)}
										>
											<FolderKanban size={12} aria-hidden="true" />
											{project.name}
										</button>
									{/if}
									{@render tagChips(item)}
									{#if canWrite && tagging}
										<button
											type="button"
											class="h-5 rounded border border-dashed border-border-strong px-1.5 text-[11.5px] font-semibold text-fg-subtle hover:border-accent hover:text-accent"
											onclick={() => startTags([item.id])}
										>
											+ Tag
										</button>
									{/if}
								</div>
							</td>
							{@render cells(item)}
							<td class="w-10 px-1.5 text-right">{@render rowMenu(item)}</td>
						</tr>
					{/each}
					{#if !subfolders.length && !shown.length && !creating && !projectsRow && !projectSubrows.length}
						<tr>
							<td
								colspan={columns.length + 3}
								class="h-[120px] px-4 text-center whitespace-normal text-fg-subtle"
							>
								{anyFilter
									? `No ${noun.many} match these filters.`
									: view.at === 'all' && virtual
										? `No projects yet. Use Add to Project… on a ${noun.one} to start one.`
										: virtual
											? `No ${noun.many} in this project yet.`
											: canWrite && !current?.system
												? `This folder is empty. Drag ${noun.many} here to file them.`
												: 'This folder is empty.'}
							</td>
						</tr>
					{/if}
				</tbody>
			</table>
		</div>
		{#if canWrite}
			<p class="mt-2.5 text-[12.5px] text-fg-subtle">
				Drag a {noun.one} onto a folder, here or in the breadcrumb, to move it. Select several to move
				or tag them together.
			</p>
		{/if}
	{/if}

	{#if chosen.length}
		<div
			class="sticky bottom-3 mx-auto mt-3 flex w-max max-w-full flex-wrap items-center gap-2 rounded-[10px] bg-fg py-2 pr-2 pl-4 text-surface shadow-overlay"
			role="region"
			aria-label="Selected {noun.many}"
		>
			<b>{chosen.length} selected</b>
			<button type="button" class="bulk-btn" onclick={() => startMove(chosen.map((i) => i.id))}>
				<FolderIcon size={14} /> Move to…
			</button>
			{#if tagging}
				<button type="button" class="bulk-btn" onclick={() => startTags(chosen.map((i) => i.id))}>
					<TagIcon size={14} /> Tags…
				</button>
			{/if}
			{#if projects && canManageProjects}
				<button
					type="button"
					class="bulk-btn"
					onclick={() => startProject(chosen.map((i) => i.id))}
				>
					<FolderKanban size={14} /> Add to Project…
				</button>
				{#if chosen.some((i) => i.projectId)}
					<button
						type="button"
						class="bulk-btn"
						onclick={() => removeFromProject(chosen.map((i) => i.id))}
					>
						<FolderMinus size={14} /> Remove from Project
					</button>
				{/if}
			{/if}
			{@render bulk?.(chosen)}
			<button type="button" class="bulk-btn" onclick={() => selected.clear()}>Clear</button>
		</div>
	{/if}
</div>

<Drawer bind:open={moving} title="Move to folder" description={targetLabel(moveTargets)}>
	{#if moveOrgs.size > 1}
		<p class="text-sm text-fg-muted">
			These {noun.many} belong to different organizations, so they can only go to no folder together.
		</p>
	{/if}
	<div class="flex flex-col gap-0.5">
		<button
			type="button"
			class="flex items-center gap-2.5 rounded-control p-2 text-left hover:bg-accent-soft {isCurrent(
				null
			)
				? 'bg-surface-sunken'
				: ''}"
			onclick={() => move(moveTargets, undefined)}
		>
			<FolderIcon size={15} aria-hidden="true" /> No folder
			{#if isCurrent(null)}<small class="ml-auto text-xs text-fg-subtle">Current</small>{/if}
		</button>
		{#each moveChoices as { folder, depth } (folder.id)}
			<button
				type="button"
				class="flex items-center gap-2.5 rounded-control p-2 text-left hover:bg-accent-soft {isCurrent(
					folder.id
				)
					? 'bg-surface-sunken'
					: ''}"
				style="padding-left: {8 + depth * 20}px"
				onclick={() => move(moveTargets, folder)}
			>
				<FolderIcon size={15} aria-hidden="true" />
				{folder.name}
				{#if isCurrent(folder.id)}<small class="ml-auto text-xs text-fg-subtle">Current</small>{/if}
			</button>
		{/each}
	</div>
	{#snippet footer()}
		<small class="text-[12.5px] text-fg-subtle">You can also drag rows onto a folder.</small>
		<span class="ml-auto"></span>
		<Button onclick={() => (moving = false)}>Cancel</Button>
	{/snippet}
</Drawer>

<Drawer bind:open={tagging_} title="Tags" description={targetLabel(tagTargets)}>
	<div class="flex flex-col">
		{#each tags.toSorted((a, b) => a.name.localeCompare(b.name)) as tag (tag.id)}
			{@const n = holding(tag.id)}
			<label
				class="flex cursor-pointer items-center gap-2.5 rounded-control p-2 hover:bg-surface-sunken"
			>
				<input
					type="checkbox"
					class="size-4 accent-accent"
					checked={n === tagTargets.length}
					indeterminate={n > 0 && n < tagTargets.length}
					onchange={() => toggleTag(tag.id)}
				/>
				<TagChip name={tag.name} tone={tag.color} />
				{#if tagTargets.length > 1 && n}
					<span class="ml-auto font-mono text-xs text-fg-subtle">{n} of {tagTargets.length}</span>
				{/if}
			</label>
		{:else}
			<p class="text-sm text-fg-muted">No tags yet.</p>
		{/each}
	</div>
	{#if canManageTags || tags.length}
		<form
			class="flex flex-col gap-1"
			onsubmit={(e) => {
				e.preventDefault();
				void addNewTag();
			}}
		>
			<Field
				label={canManageTags ? 'New tag' : 'Add a tag by name'}
				for="list-new-tag"
				hint="Added to {tagTargets.length === 1
					? `this ${noun.one}`
					: `the selected ${noun.many}`}."
			>
				<div class="flex gap-2">
					<Input
						id="list-new-tag"
						placeholder="e.g. Quarterly review"
						maxlength={50}
						bind:value={newTag}
					/>
					<Button type="submit">Add</Button>
				</div>
			</Field>
		</form>
	{/if}
	{#snippet footer()}
		<span class="ml-auto"></span>
		<Button variant="primary" onclick={() => (tagging_ = false)}>Done</Button>
	{/snippet}
</Drawer>

<Drawer bind:open={projecting} title="Add to project" description={targetLabel(projectTargets)}>
	{#if !projectFor.orgId}
		<p class="text-sm text-fg-muted">
			These {noun.many} belong to different organizations. A project holds one organization’s items, so
			add them a few at a time.
		</p>
	{:else}
		<ul class="flex flex-col gap-0.5" aria-label="Projects">
			{#each projectFor.projects as project (project.id)}
				<li>
					<button
						type="button"
						class="flex w-full items-center gap-2.5 rounded-control p-2 text-left hover:bg-accent-soft {inProject(
							project.id
						)
							? 'bg-surface-sunken'
							: ''}"
						onclick={() => setProject(projectTargets, project.id)}
					>
						<FolderKanban size={15} aria-hidden="true" />
						{project.name}
						{#if inProject(project.id)}<small class="ml-auto text-xs text-fg-subtle">
								Current
							</small>{/if}
					</button>
				</li>
			{:else}
				<li class="text-sm text-fg-muted">
					No projects in {orgName.get(projectFor.orgId) ?? 'this organization'} yet.
				</li>
			{/each}
		</ul>
		{#if newProject}
			<form
				class="flex flex-col gap-3 border-t border-border pt-3"
				onsubmit={(e) => {
					e.preventDefault();
					void createProject();
				}}
			>
				<Field label="Project name" for="list-project-name">
					<Input
						id="list-project-name"
						placeholder="e.g. New starters"
						maxlength={200}
						required
						bind:value={projectName}
						oninput={(e: Event) => {
							if (!keyEdited) projectKey = keyFromName((e.currentTarget as HTMLInputElement).value);
						}}
					/>
				</Field>
				<Field
					label="Key"
					for="list-project-key"
					hint="Lowercase letters, digits and dashes. It can’t change later."
				>
					<Input
						id="list-project-key"
						maxlength={64}
						bind:value={projectKey}
						oninput={() => (keyEdited = true)}
					/>
				</Field>
				<div class="flex justify-end">
					<Button type="submit" variant="primary">Create and Add</Button>
				</div>
			</form>
		{:else}
			<div>
				<Button variant="ghost" onclick={() => (newProject = true)}>
					<FolderPlus size={14} /> New Project…
				</Button>
			</div>
		{/if}
	{/if}
	{#snippet footer()}
		<span class="ml-auto"></span>
		<Button onclick={() => (projecting = false)}>Cancel</Button>
	{/snippet}
</Drawer>

<Dialog bind:open={editing} title={current ? `Rename or move ${current.name}` : 'Folder'}>
	<form
		class="flex flex-col gap-4"
		onsubmit={(e) => {
			e.preventDefault();
			void saveFolder();
		}}
	>
		<Field label="Folder name" for="list-folder-name">
			<Input id="list-folder-name" bind:value={editName} required maxlength={100} />
		</Field>
		<Field label="Inside" for="list-folder-parent">
			<Select id="list-folder-parent" options={parentOptions} bind:value={editParent} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (editing = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>

<style>
	.bulk-btn {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		height: 28px;
		padding: 0 9px;
		border-radius: 6px;
		border: 1px solid color-mix(in srgb, currentColor 28%, transparent);
		font-size: 12.5px;
		font-weight: 600;
	}
	.bulk-btn:hover {
		background: color-mix(in srgb, currentColor 14%, transparent);
	}
</style>
