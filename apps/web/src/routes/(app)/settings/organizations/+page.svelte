<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuItem } from '#lib/lists/menu.ts';
	import {
		buildTree,
		highlight,
		searchTerms,
		visibleRows,
		walk,
		type TreeRow
	} from '#lib/orgs/tree.ts';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { enhance, type SubmitFunction } from '$app/forms';
	import {
		Archive,
		Building,
		Building2,
		ChevronRight,
		ChevronsDownUp,
		ChevronsUpDown,
		EllipsisVertical,
		ExternalLink,
		FolderTree,
		Link,
		MoveRight,
		Network,
		Pencil,
		Plus,
		SquareArrowOutUpRight
	} from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		Field,
		Input,
		SearchBox,
		Select,
		Switch,
		toast
	} from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { DropdownMenu } from 'bits-ui';
	import { onMount, tick } from 'svelte';
	import { SvelteMap, SvelteSet } from 'svelte/reactivity';
	import type { PageProps } from './$types';

	type Org = components['schemas']['Organization'];
	type Mode = 'create' | 'rename' | 'move' | 'archive';
	type Row = TreeRow<Org>;

	let { data }: PageProps = $props();

	// ---------------------------------------------------------------- tree

	/** Up to this many orgs open fully at first; more, and only the roots do. */
	const OPEN_ALL_UP_TO = 60;
	const STORAGE_KEY = 'huxley.settings.orgTree.expanded';

	let query = $state('');
	let showArchived = $state(false);
	/** Expanded (true) or collapsed (false) by the person; the rest follow the default. */
	const expandedState = new SvelteMap<string, boolean>();
	/** The row that takes Tab focus (the tree's roving tab stop). */
	let focusId = $state<string | null>(null);
	/** The row whose ⋮ menu is open. */
	let menuFor = $state<string | null>(null);

	let canManage = $derived(data.user.grantedPermissions.includes('org:create'));
	let active = $derived(data.orgs.filter((o) => o.status === 'active'));
	let archivedCount = $derived(data.orgs.length - active.length);
	let roots = $derived(buildTree(data.orgs, showArchived));
	let rootIds = $derived(new Set(roots.map((r) => r.org.id)));
	let openAll = $derived(active.length <= OPEN_ALL_UP_TO);
	let searching = $derived(searchTerms(query).length > 0);
	let terms = $derived(searchTerms(query));
	let rows = $derived(visibleRows(roots, isExpanded, query));
	let matchCount = $derived(rows.filter((r) => r.match).length);
	let counts = $derived({
		providers: active.filter((o) => o.parentId && o.kind === 'provider').length,
		clients: active.filter((o) => o.kind === 'client').length
	});
	// Keep the tab stop on a row that is shown.
	let tabStop = $derived(
		rows.some((r) => r.node.org.id === focusId) ? focusId : (rows[0]?.node.org.id ?? null)
	);

	function isExpanded(id: string): boolean {
		const set = expandedState.get(id);
		if (set !== undefined) return set;
		return openAll || rootIds.has(id);
	}

	function save() {
		try {
			localStorage.setItem(STORAGE_KEY, JSON.stringify(Object.fromEntries(expandedState)));
		} catch {
			// Private mode or full: it just isn't remembered.
		}
	}

	function setExpanded(id: string, open: boolean) {
		expandedState.set(id, open);
		save();
	}

	function expandAll() {
		for (const node of walk(roots)) if (node.children.length) expandedState.set(node.org.id, true);
		save();
	}

	/** Collapses everything below the roots (a lone root closed would show one row). */
	function collapseAll() {
		for (const node of walk(roots)) {
			if (node.children.length) expandedState.set(node.org.id, node.level === 1);
		}
		save();
	}

	onMount(() => {
		try {
			const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') as Record<
				string,
				unknown
			>;
			const known = new Set(data.orgs.map((o) => o.id));
			for (const [id, open] of Object.entries(saved)) {
				if (known.has(id) && typeof open === 'boolean') expandedState.set(id, open);
			}
		} catch {
			// Nothing usable saved.
		}
	});

	// ---------------------------------------------------------------- keyboard

	const orgHref = (org: Org) => resolve('/(app)/settings/organizations/[id]', { id: org.id });

	async function focusRow(id: string | undefined) {
		if (!id) return;
		focusId = id;
		await tick();
		document.getElementById(`org-row-${id}`)?.focus();
	}

	function onTreeKeydown(event: KeyboardEvent) {
		// Keys inside the open ⋮ menu are the menu's.
		if ((event.target as HTMLElement).closest('[role="menu"]')) return;
		const at = rows.findIndex((r) => r.node.org.id === tabStop);
		const row = rows[at];
		if (!row) return;
		const id = row.node.org.id;
		let handled = true;
		switch (event.key) {
			case 'ArrowDown':
				void focusRow(rows[at + 1]?.node.org.id);
				break;
			case 'ArrowUp':
				void focusRow(rows[at - 1]?.node.org.id);
				break;
			case 'Home':
				void focusRow(rows[0]?.node.org.id);
				break;
			case 'End':
				void focusRow(rows.at(-1)?.node.org.id);
				break;
			case 'ArrowRight':
				if (row.hasChildren && !row.expanded) setExpanded(id, true);
				else if (row.expanded) void focusRow(rows[at + 1]?.node.org.id);
				break;
			case 'ArrowLeft':
				if (row.expanded && !searching) setExpanded(id, false);
				else void focusRow(row.node.parent?.org.id);
				break;
			case '*':
				// Opens the row's siblings (WAI-ARIA tree).
				for (const sibling of row.node.parent?.children ?? roots) {
					if (sibling.children.length) expandedState.set(sibling.org.id, true);
				}
				save();
				break;
			case 'Enter':
				void goto(orgHref(row.node.org));
				break;
			case 'ContextMenu':
				menuFor = id;
				break;
			case 'F10':
				if (event.shiftKey) menuFor = id;
				else handled = false;
				break;
			default:
				handled = typeAhead(event, at);
		}
		if (handled) event.preventDefault();
	}

	/** A letter moves to the next row whose name starts with it. */
	function typeAhead(event: KeyboardEvent, at: number): boolean {
		if (event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey) return false;
		const key = event.key.toLowerCase();
		if (!/\p{L}|\p{N}/u.test(key)) return false;
		for (let step = 1; step <= rows.length; step++) {
			const row = rows[(at + step) % rows.length];
			if (row.node.org.name.toLowerCase().startsWith(key)) {
				void focusRow(row.node.org.id);
				return true;
			}
		}
		return false;
	}

	async function copyLink(org: Org) {
		try {
			await navigator.clipboard.writeText(new URL(orgHref(org), page.url.origin).href);
			toast.push({ title: 'Link copied.', tone: 'success' });
		} catch {
			toast.push({ title: 'Could not copy the link.', tone: 'danger' });
		}
	}

	// ---------------------------------------------------------------- dialog

	let open = $state(false);
	let mode = $state<Mode>('create');
	let target = $state<Org | null>(null);
	let kind = $state('client');
	let newParent = $state('');
	let dialogError = $state('');

	const titles: Record<Mode, string> = {
		create: 'Add Sub-Organization',
		rename: 'Rename Organization',
		move: 'Move Organization',
		archive: 'Archive Organization'
	};

	function openDialog(next: Mode, org: Org) {
		mode = next;
		target = org;
		kind = 'client';
		dialogError = '';
		newParent = '';
		open = true;
	}

	/** Orgs that can be a new parent: active, not the org itself or its descendants. */
	function moveTargets(org: Org) {
		const blocked = new SvelteSet([org.id]);
		for (const o of data.orgs) {
			if (o.parentId && blocked.has(o.parentId)) blocked.add(o.id);
		}
		return active
			.filter((o) => !blocked.has(o.id) && o.id !== org.parentId)
			.map((o) => ({ value: o.id, label: `${'— '.repeat(o.depth - 1)}${o.name}` }));
	}

	const onResult: SubmitFunction = () => {
		dialogError = '';
		const parent = mode === 'create' ? target?.id : mode === 'move' ? newParent : undefined;
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				open = false;
				// Show where it went.
				if (parent) setExpanded(parent, true);
				toast.push({ title: String(result.data?.message ?? 'Saved'), tone: 'success' });
			} else if (result.type === 'failure') {
				dialogError = String(result.data?.message ?? 'Something went wrong. Try again.');
			}
		};
	};

	// ---------------------------------------------------------------- display

	const kindLabel = (org: Org) =>
		!org.parentId ? 'Parent Provider' : org.kind === 'provider' ? 'Provider' : 'Client';
	const kindTone = (org: Org) =>
		!org.parentId ? 'accent' : org.kind === 'provider' ? 'info' : 'neutral';
	const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
</script>

<PageTitle title="Organizations · Settings" />

{#snippet rowMenu(org: Org)}
	{@const manage = canManage && org.status === 'active'}
	<DropdownMenu.Root
		open={menuFor === org.id}
		onOpenChange={(next) => (menuFor = next ? org.id : null)}
	>
		<DropdownMenu.Trigger
			class="grid size-7 place-items-center rounded-control text-fg-subtle hover:bg-surface hover:text-fg data-[state=open]:bg-surface data-[state=open]:text-fg"
			aria-label="Actions for {org.name}"
			tabindex={-1}
		>
			<EllipsisVertical size={16} />
		</DropdownMenu.Trigger>
		<DropdownMenu.Portal>
			<DropdownMenu.Content
				align="end"
				sideOffset={4}
				class="z-50 flex min-w-52 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay outline-none"
				aria-label="Actions for {org.name}"
			>
				<DropdownMenu.Item class={menuItem()}>
					{#snippet child({ props })}
						<a {...props} href={orgHref(org)}>
							<SquareArrowOutUpRight size={15} class="text-fg-subtle" /> Open
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class={menuItem()}>
					{#snippet child({ props })}
						<a {...props} href={orgHref(org)} target="_blank" rel="noopener">
							<ExternalLink size={15} class="text-fg-subtle" /> Open in New Tab
						</a>
					{/snippet}
				</DropdownMenu.Item>
				<DropdownMenu.Item class={menuItem()} onSelect={() => copyLink(org)}>
					<Link size={15} class="text-fg-subtle" /> Copy Link
				</DropdownMenu.Item>
				{#if manage}
					<DropdownMenu.Separator class="my-1 h-px bg-border" />
					<DropdownMenu.Item class={menuItem()} onSelect={() => openDialog('create', org)}>
						<Plus size={15} class="text-fg-subtle" /> Add Sub-Organization…
					</DropdownMenu.Item>
					<DropdownMenu.Item class={menuItem()} onSelect={() => openDialog('rename', org)}>
						<Pencil size={15} class="text-fg-subtle" /> Rename…
					</DropdownMenu.Item>
					{#if org.parentId}
						<DropdownMenu.Item class={menuItem()} onSelect={() => openDialog('move', org)}>
							<MoveRight size={15} class="text-fg-subtle" /> Move…
						</DropdownMenu.Item>
						<DropdownMenu.Separator class="my-1 h-px bg-border" />
						<DropdownMenu.Item
							class={menuItem('archive')}
							onSelect={() => openDialog('archive', org)}
						>
							<Archive size={15} /> Archive…
						</DropdownMenu.Item>
					{/if}
				{/if}
			</DropdownMenu.Content>
		</DropdownMenu.Portal>
	</DropdownMenu.Root>
{/snippet}

{#snippet treeRow(row: Row)}
	{@const org = row.node.org}
	{@const archived = org.status === 'archived'}
	{@const level = row.node.level}
	{@const KindIcon = !org.parentId ? Building : org.kind === 'provider' ? Network : Building2}
	<div
		id="org-row-{org.id}"
		role="treeitem"
		aria-label={org.name}
		aria-describedby="org-kind-{org.id}"
		aria-level={level}
		aria-posinset={row.posinset}
		aria-setsize={row.setsize}
		aria-expanded={row.hasChildren ? row.expanded : undefined}
		aria-selected={tabStop === org.id}
		tabindex={tabStop === org.id ? 0 : -1}
		data-org-id={org.id}
		class="group relative flex h-10 items-stretch rounded-control pr-1.5 pl-2 outline-none hover:bg-surface-sunken focus-visible:bg-accent-soft focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
		onfocus={() => (focusId = org.id)}
	>
		<!-- Guide lines: an ancestor's line runs on down to its later siblings. -->
		{#each row.guides as line, i (i)}
			<span class="relative w-6 shrink-0" aria-hidden="true">
				{#if line}<span class="absolute inset-y-0 left-1/2 w-px bg-border-strong"></span>{/if}
			</span>
		{/each}
		{#if level > 1}
			<span class="relative w-6 shrink-0" aria-hidden="true">
				<span class="absolute top-0 left-1/2 w-px bg-border-strong {row.last ? 'h-1/2' : 'h-full'}"
				></span>
				<span class="absolute top-1/2 left-1/2 h-px w-1/2 bg-border-strong"></span>
			</span>
		{/if}

		<!-- Chevron, with a line down to the children when open. -->
		<span class="relative grid w-6 shrink-0 place-items-center">
			{#if row.expanded}
				<span
					class="absolute top-[calc(50%+9px)] bottom-0 left-1/2 w-px bg-border-strong"
					aria-hidden="true"
				></span>
			{/if}
			{#if row.hasChildren && !searching}
				<button
					type="button"
					tabindex={-1}
					class="grid size-[18px] place-items-center rounded text-fg-subtle hover:bg-surface hover:text-fg"
					aria-label="{row.expanded ? 'Collapse' : 'Expand'} {org.name}"
					onclick={() => {
						setExpanded(org.id, !row.expanded);
						void focusRow(org.id);
					}}
				>
					<ChevronRight
						size={14}
						class="transition-transform {row.expanded ? 'rotate-90' : ''}"
						aria-hidden="true"
					/>
				</button>
			{:else if row.hasChildren}
				<ChevronRight size={14} class="rotate-90 text-fg-subtle/60" aria-hidden="true" />
			{:else}
				<span class="size-1.5 rounded-full bg-border-strong" aria-hidden="true"></span>
			{/if}
		</span>

		<div class="flex min-w-0 flex-1 items-center gap-2.5 pl-1.5">
			<KindIcon
				size={16}
				class="shrink-0 {!org.parentId ? 'text-accent' : 'text-fg-subtle'}"
				aria-hidden="true"
			/>
			<a
				href={orgHref(org)}
				tabindex={-1}
				class="min-w-0 truncate text-sm hover:underline {level === 1
					? 'font-semibold'
					: 'font-medium'} {archived ? 'text-fg-muted line-through' : 'text-fg'}"
			>
				{#each highlight(org.name, terms) as part, i (i)}{#if part.hit}<mark
							class="rounded-[3px] bg-warning-soft px-px text-fg"
						>
							{part.text}
						</mark>{:else}{part.text}{/if}{/each}
			</a>
			<span id="org-kind-{org.id}" class="flex items-center gap-1.5">
				<Badge tone={kindTone(org)}>{kindLabel(org)}</Badge>
				{#if archived}<Badge tone="warning">Archived</Badge>{/if}
			</span>
		</div>

		<div class="ml-3 flex shrink-0 items-center gap-2">
			{#if row.node.descendants > 0}
				<span
					class="hidden text-xs text-fg-subtle tabular-nums sm:inline"
					title="{plural(row.node.children.length, 'direct sub-organization')}, {row.node
						.descendants} in all"
				>
					{plural(row.node.descendants, 'sub-org')}
				</span>
			{/if}
			{@render rowMenu(org)}
		</div>
	</div>
{/snippet}

<section class="rounded-card border border-border bg-surface">
	<header class="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-border px-5 py-3.5">
		<FolderTree size={18} class="text-fg-muted" aria-hidden="true" />
		<h2 class="text-sm font-semibold text-fg">Organization Tree</h2>
		<p class="text-sm text-fg-muted">
			{active.length} active · {plural(counts.providers, 'provider')} · {plural(
				counts.clients,
				'client'
			)}{#if archivedCount}&nbsp;· {archivedCount} archived{/if}
		</p>
	</header>

	<div class="flex flex-wrap items-center gap-2 border-b border-border px-5 py-2.5">
		<SearchBox label="Search organizations" bind:value={query} class="w-72" />
		<Button size="sm" variant="ghost" onclick={expandAll} disabled={searching}>
			<ChevronsUpDown size={14} /> Expand All
		</Button>
		<Button size="sm" variant="ghost" onclick={collapseAll} disabled={searching}>
			<ChevronsDownUp size={14} /> Collapse All
		</Button>
		{#if archivedCount}
			<label class="ml-1 flex items-center gap-2 text-[13px] text-fg-muted">
				<Switch bind:checked={showArchived} /> Show Archived
			</label>
		{/if}
		<p class="ml-auto text-[13px] text-fg-subtle" aria-live="polite">
			{#if searching}{plural(matchCount, 'match', 'matches')}{/if}
		</p>
	</div>

	{#if rows.length}
		<div
			role="tree"
			aria-label="Organizations"
			class="flex flex-col p-2"
			tabindex={-1}
			onkeydown={onTreeKeydown}
		>
			{#each rows as row (row.node.org.id)}
				{@render treeRow(row)}
			{/each}
		</div>
	{:else if searching}
		<div class="flex flex-col items-center gap-2 px-5 py-10 text-center">
			<p class="text-sm text-fg-muted">No organizations match “{query.trim()}”.</p>
			<Button size="sm" variant="ghost" onclick={() => (query = '')}>Clear Search</Button>
		</div>
	{:else}
		<p class="px-5 py-10 text-center text-sm text-fg-muted">No organizations to show.</p>
	{/if}
</section>

<Dialog bind:open title={titles[mode]} description={target ? target.name : undefined}>
	{#if target}
		<form method="POST" action="?/{mode}" use:enhance={onResult} class="flex flex-col gap-4">
			<input type="hidden" name="id" value={target.id} />
			<input type="hidden" name="version" value={target.version} />
			{#if dialogError}
				<p
					role="alert"
					class="rounded-control border border-danger/30 bg-danger-soft px-3 py-2 text-sm text-danger"
				>
					{dialogError}
				</p>
			{/if}

			{#if mode === 'create'}
				<input type="hidden" name="parentId" value={target.id} />
				<Field label="Name" for="org-name" required>
					<Input id="org-name" name="name" required maxlength={200} />
				</Field>
				<Field
					label="Type"
					for="org-kind"
					hint="Clients are customers. Providers are MSP brands or divisions."
				>
					<Select
						id="org-kind"
						name="kind"
						bind:value={kind}
						options={target.kind === 'client'
							? [{ value: 'client', label: 'Client' }]
							: [
									{ value: 'client', label: 'Client' },
									{ value: 'provider', label: 'Provider' }
								]}
					/>
				</Field>
			{:else if mode === 'rename'}
				<Field label="Name" for="org-rename" required>
					<Input id="org-rename" name="name" required maxlength={200} value={target.name} />
				</Field>
			{:else if mode === 'move'}
				<Field label="New Parent" for="org-parent" hint="Its sub-organizations move with it.">
					<Select
						id="org-parent"
						name="parentId"
						required
						placeholder="Choose an organization"
						bind:value={newParent}
						options={moveTargets(target)}
					/>
				</Field>
			{:else}
				<p class="text-sm text-fg-muted">
					Archived organizations are hidden from day-to-day use but keep their history. It must have
					no active sub-organizations.
				</p>
			{/if}

			<div class="flex justify-end gap-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant={mode === 'archive' ? 'danger' : 'primary'}>
					{mode === 'create' ? 'Create' : mode === 'archive' ? 'Archive' : 'Save'}
				</Button>
			</div>
		</form>
	{/if}
</Dialog>
