<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance } from '#lib/enhance.ts';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { resolve } from '$app/paths';
	import { DropdownMenu } from 'bits-ui';
	import { tick } from 'svelte';
	import {
		Badge,
		Button,
		Dialog,
		Drawer,
		FilterMenu,
		Tabs,
		tray,
		type FilterOption,
		Table
	} from '@usehuxley/ui';
	import {
		Archive,
		ArchiveRestore,
		EllipsisVertical,
		FolderMinus,
		Plus,
		Search,
		Tag as TagIcon,
		Trash2
	} from '@lucide/svelte';
	import TagChip from '#lib/lists/TagChip.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import { toastMessages } from '#lib/library/editor.svelte.ts';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import { newInProject } from '#lib/lists/projects.ts';
	import { KINDS, type ProjectKind } from '#lib/projects/kinds.ts';
	import AssistantTab from '#lib/projects/AssistantTab.svelte';
	import KnowledgeTab from '#lib/projects/KnowledgeTab.svelte';
	import PackTab from '#lib/projects/PackTab.svelte';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let project = $derived(data.project);
	let can = (p: string) => data.user.grantedPermissions.includes(p);
	let canManage = $derived(can('engine_project:manage'));

	$effect(() => {
		tray.open({
			key: `engine-project:${project.id}`,
			kind: 'other',
			href: `/engine/studio/${project.id}`,
			title: project.name,
			subtitle: 'Project'
		});
	});
	toastMessages(() => form);

	// The items' tags, and the Tags filter (across every kind).
	let tagById = $derived(new Map(data.tagging.allTags.map((t) => [t.id, t])));
	let tagFilter: string[] = $state([]);
	let tagOptions: FilterOption[] = $derived(
		data.tagging.allTags
			.map((t) => ({
				value: t.id,
				label: t.name,
				count: data.groups.flatMap((g) => g.rows).filter((r) => r.tagIds.includes(t.id)).length
			}))
			.filter((o) => o.count > 0 || tagFilter.includes(o.value))
			.toSorted((a, b) => a.label.localeCompare(b.label))
	);
	const rowTags = (tagIds: string[]) =>
		tagIds
			.map((id) => tagById.get(id))
			.filter((t) => !!t)
			.toSorted((a, b) => a.name.localeCompare(b.name));

	let groups = $derived(
		data.groups.map((g) => ({
			...g,
			info: KINDS.find((k) => k.kind === g.kind)!,
			shown: tagFilter.length
				? g.rows.filter((r) => r.tagIds.some((t) => tagFilter.includes(t)))
				: g.rows
		}))
	);

	/** Where an item opens: its editor. */
	function editorOf(kind: ProjectKind, id: string): string {
		switch (kind) {
			case 'workflow':
				return resolve('/(app)/workflows/[id]', { id });
			case 'form':
				return can('form:manage')
					? resolve('/(app)/forms/[id]/edit', { id })
					: resolve('/(app)/forms/[id]', { id });
			case 'script':
				return resolve('/(app)/scripts/[id]', { id });
			case 'snippet':
				return resolve('/(app)/snippets/[id]', { id });
			case 'dataset':
				return resolve('/(app)/datasets/[id]', { id });
			case 'report':
				return resolve('/(app)/reports/[id]', { id });
			case 'report_block':
				return resolve('/(app)/report-blocks/[id]', { id });
			case 'widget':
				return resolve('/(app)/widgets/[id]', { id });
			case 'dashboard':
				return can('dashboard:manage')
					? resolve('/(app)/dashboards/[id]/edit', { id })
					: resolve('/(app)/dashboards/[id]', { id });
		}
	}
	/** The kind's list, with its New … dialog open for this project. */
	function newHref(kind: ProjectKind): string {
		const list = {
			workflow: resolve('/(app)/workflows'),
			form: resolve('/(app)/forms'),
			script: resolve('/(app)/scripts'),
			snippet: resolve('/(app)/snippets'),
			dataset: resolve('/(app)/datasets'),
			report: resolve('/(app)/reports'),
			report_block: resolve('/(app)/report-blocks'),
			widget: resolve('/(app)/widgets'),
			dashboard: resolve('/(app)/engine/dashboards')
		}[kind];
		return newInProject(list, project.id);
	}

	// The Add Existing… drawer.
	let adding = $state<ProjectKind | null>(null);
	let addOpen = $state(false);
	let addQuery = $state('');
	let addGroup = $derived(groups.find((g) => g.kind === adding));
	let addShown = $derived(
		(addGroup?.candidates ?? []).filter((c) =>
			`${c.name} ${c.key}`.toLowerCase().includes(addQuery.trim().toLowerCase())
		)
	);
	let picked: string[] = $state([]);
	function startAdding(kind: ProjectKind) {
		adding = kind;
		addQuery = '';
		picked = [];
		addOpen = true;
	}

	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	const MENU_ITEM =
		'flex cursor-default items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] outline-none data-highlighted:bg-surface-sunken';
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });

	let removeForm = $state<HTMLFormElement>();
	let removing = $state<{ kind: ProjectKind; id: string } | null>(null);
	async function remove(kind: ProjectKind, id: string) {
		removing = { kind, id };
		await tick();
		removeForm?.requestSubmit();
	}

	// The open tab is in the address (`?tab=knowledge&page=…`,
	// `?tab=assistant&conversation=…`).
	let tab = $derived(data.tab);
	function openTab(value: string) {
		if (value === tab) return;
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page's own address
		void goto(value === 'overview' ? '?' : `?tab=${value}`, { reset: false });
	}
	let pageCount = $derived(data.pages.length);
</script>

<PageTitle title={`${project.name} · Studio`} />

<!-- What Remove from Project submits. -->
<form bind:this={removeForm} method="POST" action="?/remove" class="hidden" use:enhance={keep}>
	<input type="hidden" name="kind" value={removing?.kind ?? ''} />
	<input type="hidden" name="itemId" value={removing?.id ?? ''} />
</form>

<div class="flex min-h-0 flex-1 flex-col">
	<EditorHeader
		section="Studio"
		sectionHref={resolve('/(app)/engine/studio')}
		crumbs={[]}
		name={project.name}
		itemKey={project.key}
		renameLabel="Rename or describe the project"
		onrename={canManage ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			{#if project.archived}<Badge tone="neutral">Archived</Badge>{/if}
		{/snippet}
		{#snippet actions()}
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canManage}
				canManageTags={can('tag:manage')}
				noun="project"
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if canManage}
				<form
					method="POST"
					action={project.archived ? '?/restore' : '?/archive'}
					use:enhance={() => {
						close();
						return keep();
					}}
				>
					<button type="submit" class={menuButton(project.archived ? 'default' : 'archive')}>
						{#if project.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				<button
					type="button"
					class={menuButton('delete')}
					onclick={() => {
						close();
						deleteOpen = true;
					}}
				>
					<Trash2 size={15} /> Delete…
				</button>
			{:else}
				<p class="px-2 py-1.5 text-[13px] text-fg-muted">Nothing more here.</p>
			{/if}
		{/snippet}
	</EditorHeader>

	{#if project.archived}
		<div
			class="flex flex-wrap items-center gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-[13px] text-fg md:px-[18px]"
			role="status"
		>
			<span>
				<span class="font-semibold">This project is archived.</span> It's hidden from lists and pickers,
				and takes no new items until it's restored. Its items stay in it.
			</span>
		</div>
	{/if}

	<div class="flex flex-col gap-4 px-4 py-5 md:px-8">
		{#if project.description}
			<p class="max-w-3xl text-sm whitespace-pre-line text-fg-muted">{project.description}</p>
		{/if}
		<Tabs
			label="Project"
			bind:value={() => tab, openTab}
			items={[
				{ value: 'overview', label: 'Overview' },
				{ value: 'knowledge', label: 'Knowledge' },
				{ value: 'assistant', label: 'Assistant' },
				{ value: 'pack', label: 'Pack' }
			]}
		>
			{#snippet panel(value: string)}
				{#if value === 'knowledge' && tab === 'knowledge'}
					<!-- Only while open: it asks before leaving with changes that aren't saved. -->
					<KnowledgeTab
						projectId={project.id}
						pages={data.pages}
						current={data.knowledgePage}
						missing={data.missingPage}
						canEdit={canManage && !project.archived}
						readOnlyNote={project.archived
							? "This project is archived, so its pages can't be changed."
							: canManage
								? null
								: "You can read this project's pages but not change them."}
					/>
				{:else if value === 'assistant' && tab === 'assistant'}
					<AssistantTab
						{project}
						assistant={data.assistant}
						open={page.url.searchParams.get('conversation')}
						canSetUp={can('ai:manage')}
						error={form && 'assistant' in form ? form.message : null}
					/>
				{:else if value === 'pack' && tab === 'pack'}
					{#key data.packPlan}
						<PackTab
							{project}
							plan={data.packPlan?.plan ?? null}
							orgName={data.packPlan?.orgName ?? null}
							canExport={can('pack:install')}
							pageCount={data.pages.length}
						/>
					{/key}
				{:else if value === 'overview'}
					<div class="flex flex-col gap-4">
						<div class="flex flex-wrap items-center gap-3">
							<p class="text-[13px] text-fg-muted">
								Knowledge:
								<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- this page's own address -->
								<a href="?tab=knowledge" class="font-semibold text-accent hover:underline">
									{pageCount}
									{pageCount === 1 ? 'page' : 'pages'}
								</a>
							</p>
							{#if tagOptions.length}
								<div class="ml-auto flex items-center gap-2">
									<FilterMenu
										label="Tags"
										icon={TagIcon}
										options={tagOptions}
										bind:selected={tagFilter}
									>
										{#snippet item(option: { value: string; label: string })}
											<TagChip name={option.label} tone={tagById.get(option.value)?.color} />
										{/snippet}
									</FilterMenu>
								</div>
							{/if}
						</div>
						{#each groups as g (g.kind)}
							<section
								class="rounded-card border border-border bg-surface"
								aria-labelledby="group-{g.kind}"
							>
								<div class="flex flex-wrap items-center gap-2 border-b border-border px-4 py-2.5">
									<h2 id="group-{g.kind}" class="text-[15px] font-bold text-fg">
										{g.info.title}
									</h2>
									<span class="text-[12.5px] text-fg-subtle">{g.rows.length}</span>
									{#if canManage && can(g.info.write)}
										<div class="ml-auto flex flex-wrap items-center gap-2">
											<Button
												size="sm"
												variant="ghost"
												disabled={project.archived}
												onclick={() => startAdding(g.kind)}
											>
												Add Existing…
											</Button>
											{#if project.archived}
												<Button size="sm" disabled>
													<Plus size={14} /> New {g.info.title.slice(0, -1)}
												</Button>
											{:else}
												<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- newHref() resolves the list -->
												<Button size="sm" href={newHref(g.kind)}>
													<Plus size={14} /> New {g.info.title.slice(0, -1)}
												</Button>
											{/if}
										</div>
									{/if}
								</div>
								{#if g.shown.length}
									<Table card={false} aria-label={g.info.title}>
										<tbody>
											{#each g.shown as row (row.id)}
												<tr class="border-b border-border last:border-b-0 hover:bg-surface-sunken">
													<td class="h-[48px] px-4 py-1.5">
														<div class="flex items-center gap-2">
															<!-- eslint-disable svelte/no-navigation-without-resolve -- editorOf() resolves it -->
															<a
																data-row-link
																href={editorOf(g.kind, row.id)}
																class="font-bold hover:underline {row.archived
																	? 'text-fg-subtle'
																	: 'text-fg'}"
															>
																{row.name}
															</a>
															<!-- eslint-enable svelte/no-navigation-without-resolve -->
															{#if row.archived}<Chip>Archived</Chip>{/if}
															{#each rowTags(row.tagIds) as tag (tag.id)}
																<TagChip
																	name={tag.name}
																	tone={tag.color}
																	title="Show only {tag.name}"
																	onclick={() => (tagFilter = [tag.id])}
																/>
															{/each}
														</div>
													</td>
													<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">
														{row.key}
													</td>
													<td class="px-2.5 whitespace-nowrap">
														{#if row.version}
															<VersionCell
																currentVersion={row.version.current}
																draftChanged={row.version.draftChanged}
															/>
														{/if}
													</td>
													<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
														{row.updatedAt ? ago(row.updatedAt) : ''}
													</td>
													<td class="w-10 px-1.5 text-right">
														{#if canManage && can(g.info.write)}
															<DropdownMenu.Root>
																<DropdownMenu.Trigger
																	class="grid size-8 place-items-center rounded-control text-fg-subtle hover:bg-surface hover:text-fg data-[state=open]:bg-surface data-[state=open]:text-fg"
																	aria-label="Actions for {row.name}"
																>
																	<EllipsisVertical size={16} />
																</DropdownMenu.Trigger>
																<DropdownMenu.Portal>
																	<DropdownMenu.Content
																		align="end"
																		sideOffset={4}
																		class="z-50 flex min-w-48 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay outline-none"
																		aria-label="Actions for {row.name}"
																	>
																		<DropdownMenu.Item
																			class="{MENU_ITEM} text-fg"
																			onSelect={() => remove(g.kind, row.id)}
																		>
																			<FolderMinus size={15} class="text-fg-subtle" /> Remove from Project
																		</DropdownMenu.Item>
																	</DropdownMenu.Content>
																</DropdownMenu.Portal>
															</DropdownMenu.Root>
														{/if}
													</td>
												</tr>
											{/each}
										</tbody>
									</Table>
								{:else}
									<p class="px-4 py-5 text-[13px] text-fg-subtle">
										{g.rows.length
											? `No ${g.info.plural} here have these tags.`
											: `No ${g.info.plural} in this project yet.`}
									</p>
								{/if}
							</section>
						{:else}
							<p class="text-sm text-fg-subtle">You can't see any of this project's items.</p>
						{/each}
					</div>
				{/if}
			{/snippet}
		</Tabs>
	</div>
</div>

<Drawer
	bind:open={addOpen}
	title="Add {addGroup?.info.plural ?? 'items'}"
	description="{addGroup?.info.title ??
		'Items'} of this project's organization that aren't in a project."
>
	<form
		method="POST"
		action="?/add"
		id="add-form"
		class="flex flex-col gap-3"
		use:enhance={() =>
			async ({ result, update }) => {
				await update({ reset: false });
				if (result.type === 'success') addOpen = false;
			}}
	>
		<input type="hidden" name="kind" value={adding ?? ''} />
		<label
			class="inline-flex h-[30px] items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search {addGroup?.info.plural ?? 'items'}"
				aria-label="Search {addGroup?.info.plural ?? 'items'}"
				autocomplete="off"
				bind:value={addQuery}
			/>
		</label>
		<div class="flex flex-col">
			{#each addShown as c (c.id)}
				<label
					class="flex cursor-pointer items-center gap-2.5 rounded-control p-2 hover:bg-surface-sunken"
				>
					<input
						type="checkbox"
						class="size-4 accent-accent"
						name="itemId"
						value={c.id}
						bind:group={picked}
					/>
					<span class="min-w-0 flex-1">
						<span class="block truncate text-sm font-semibold text-fg">{c.name}</span>
						<span class="block truncate font-mono text-xs text-fg-subtle">{c.key}</span>
					</span>
				</label>
			{:else}
				<p class="p-2 text-[13px] text-fg-subtle">
					{addQuery.trim()
						? 'Nothing matches.'
						: `Every ${addGroup?.info.one ?? 'item'} of this organization is in a project already.`}
				</p>
			{/each}
		</div>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (addOpen = false)}>Cancel</Button>
		<Button type="submit" form="add-form" variant="primary" disabled={picked.length === 0}>
			Add to Project{picked.length > 1 ? ` (${picked.length})` : ''}
		</Button>
	{/snippet}
</Drawer>

<RenameDialog bind:open={renameOpen} name={project.name} description={project.description} />

<Dialog bind:open={deleteOpen} title="Delete {project.name}?">
	<form method="POST" action="?/delete" class="flex flex-col gap-4" use:enhance>
		<p class="text-sm text-fg">
			Its items are kept. They just leave the project and stay in their folders.
		</p>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (deleteOpen = false)}>Cancel</Button>
			<Button type="submit" variant="danger">Delete Project</Button>
		</div>
	</form>
</Dialog>
