<!--
	The dashboard designer (ADR-134): the draft's grid on a canvas with each
	widget's live numbers, and a side panel: the selected cell's settings,
	or with nothing selected, the dashboard's (its range, where it shows) and
	adding cells: a library widget, a one-off widget or text. Save Draft and
	Publish like the library items; people see the published version.
-->
<script lang="ts">
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { untrack } from 'svelte';
	import {
		ChartColumn,
		Eye,
		History,
		LayoutDashboard,
		Plus,
		RefreshCw,
		RotateCcw,
		Search,
		Trash2,
		Type
	} from '@lucide/svelte';
	import { Badge, Button, Dialog, Field, Input, Select, tray } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { RANGES } from '#lib/dashboards/spec.ts';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { toastMessages } from '#lib/library/editor.svelte.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import { defaultSize, newSpec, type Source } from '#lib/widgets/spec.ts';
	import {
		full,
		newId,
		nextSpot,
		settle,
		type Cell,
		type DashboardSpec,
		type LibraryWidget,
		type RenderedCell
	} from '../grid.ts';
	import CellPanel from './CellPanel.svelte';
	import { PANELS, panelInfo, type PanelInfo } from '#lib/home/panels.ts';
	import GridCanvas from './GridCanvas.svelte';

	type Dashboard = components['schemas']['Dashboard'];
	type Tag = components['schemas']['Tag'];

	let {
		dashboard,
		versions,
		available,
		sources,
		portalSources,
		orgs,
		canShare,
		tagging = null,
		canManageTags = false,
		form
	}: {
		dashboard: Dashboard;
		versions: components['schemas']['DashboardVersion'][];
		/** Library widgets it can place. */
		available: LibraryWidget[];
		sources: Source[];
		portalSources: string[];
		orgs: { value: string; label: string }[];
		/** May share a personal dashboard with its organization. */
		canShare: boolean;
		/** A shared dashboard's tags and every tag (personal ones take none). */
		tagging?: { tags: Tag[]; allTags: Tag[] } | null;
		/** May make new tags. */
		canManageTags?: boolean;
		form: { message?: string; spec?: string } | null | undefined;
	} = $props();

	let selfHref = $derived(resolve('/(app)/dashboards/[id]/edit', { id: dashboard.id }));
	$effect(() => {
		tray.open({
			key: `dashboard:${dashboard.id}`,
			kind: 'other',
			href: selfHref,
			title: dashboard.name,
			subtitle: 'Dashboard'
		});
	});
	toastMessages(() => form);

	const saved = (): DashboardSpec => full(dashboard.draft ?? dashboard.spec);
	const fromDraft = (): DashboardSpec =>
		JSON.parse(
			form && typeof form.spec === 'string' ? form.spec : JSON.stringify(saved())
		) as DashboardSpec;
	let spec = $state<DashboardSpec>(fromDraft());
	let savedAt = $state(untrack(() => dashboard.revision));
	$effect(() => {
		if (dashboard.revision !== savedAt) {
			savedAt = dashboard.revision;
			spec = fromDraft();
		}
	});
	let specJson = $derived(JSON.stringify(spec));
	let unsaved = $derived(specJson !== JSON.stringify(saved()));
	const kept = keepUnsaved({
		key: () => `dashboard:${dashboard.id}`,
		revision: () => dashboard.revision,
		unsaved: () => unsaved,
		value: () => specJson,
		restore: (v) => (spec = JSON.parse(v) as DashboardSpec)
	});
	function discard() {
		spec = JSON.parse(JSON.stringify(saved())) as DashboardSpec;
		kept.discard();
	}

	// The library widgets: those it places (even if not placeable now) and those it can.
	let library = $derived([
		...available,
		...Object.values(dashboard.library).filter((w) => !available.some((a) => a.key === w.key))
	]);
	const titleOf = (c: Cell) =>
		c.title ||
		(c.widget ? (library.find((w) => w.key === c.widget)?.name ?? c.widget) : '') ||
		(c.panel ? (panelInfo(c.panel)?.title ?? 'Panel') : '') ||
		(c.text ? (c.text.heading ?? 'Text') : 'Widget');

	// The live preview: the whole grid, a moment after each change.
	let range = $state(untrack(() => spec.range));
	let numbersFor = $state('');
	let rendered = $state<Record<string, RenderedCell>>({});
	let problem = $state('');
	let loading = $state(false);
	let asked = 0;
	async function refresh() {
		const n = ++asked;
		loading = true;
		try {
			const res = await fetch('/dashboards/preview', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					orgId: dashboard.orgId,
					spec,
					range,
					numbersFor: numbersFor || null
				})
			});
			const body = (await res.json()) as {
				cells?: RenderedCell[];
				detail?: string;
				title?: string;
				errors?: { pointer: string; message: string }[];
			};
			if (n !== asked) return;
			if (res.ok) {
				rendered = Object.fromEntries((body.cells ?? []).map((c) => [c.id, c]));
				problem = '';
			} else {
				const field = body.errors?.[0];
				problem = field
					? `${field.pointer}: ${field.message}`
					: (body.detail ?? body.title ?? 'Could not show it.');
			}
		} catch {
			if (n === asked) problem = 'Could not show it.';
		} finally {
			if (n === asked) loading = false;
		}
	}
	let timer: ReturnType<typeof setTimeout> | undefined;
	$effect(() => {
		void specJson;
		void range;
		void numbersFor;
		clearTimeout(timer);
		timer = setTimeout(() => void refresh(), 500);
		return () => clearTimeout(timer);
	});

	let selected = $state<string | null>(null);
	let selectedIndex = $derived(spec.cells.findIndex((c) => c.id === selected));

	function add(cell: Omit<Cell, 'id' | 'x' | 'y' | 'w' | 'h'>, size: { w: number; h: number }) {
		const id = newId(spec.cells);
		spec.cells = [...spec.cells, { id, ...nextSpot(spec.cells, size.w, size.h), ...cell }];
		selected = id;
	}
	function addLibrary(w: LibraryWidget) {
		add({ widget: w.key }, w.spec.size ?? defaultSize(w.spec.visual.type));
		picking = false;
	}
	function addOneOff() {
		const first = sources.find((s) => s.key === 'tickets') ?? sources[0];
		add({ title: 'New widget', inline: newSpec(first?.key ?? 'runs') }, { w: 3, h: 2 });
	}
	function addPanel(p: PanelInfo) {
		add({ panel: p.value }, p.size);
		pickingPanel = false;
	}
	let pickingPanel = $state(false);
	function addText() {
		add({ text: { heading: 'A heading', body: null } }, { w: 12, h: 1 });
	}
	function remove() {
		spec.cells = spec.cells.filter((c) => c.id !== selected);
		selected = null;
	}

	let picking = $state(false);
	let pickQuery = $state('');
	let picks = $derived(
		available.filter((w) =>
			`${w.name} ${w.key}`.toLowerCase().includes(pickQuery.trim().toLowerCase())
		)
	);

	let versionsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let resetOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();
	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
			e.preventDefault();
			if (unsaved) saveForm?.requestSubmit();
		}
	}
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });
	const head = 'text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase';
</script>

<svelte:window {onkeydown} />

<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="draft-form"
	class="hidden"
	use:enhance={keep}
>
	<input type="hidden" name="revision" value={dashboard.revision} />
	<input type="hidden" name="spec" value={specJson} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Dashboards"
		sectionHref={resolve('/(app)/engine/dashboards')}
		crumbs={[]}
		name={dashboard.name}
		itemKey={dashboard.key ?? ''}
		renameLabel="Rename or describe the dashboard"
		onrename={() => (renameOpen = true)}
	>
		{#snippet badges()}
			{#if dashboard.ownerUserId}<Badge tone="neutral">Personal</Badge>{/if}
			{#if dashboard.builtin}
				<Badge tone="neutral">Built-In</Badge>
				{#if dashboard.builtinChanged}<Badge tone="warning">Changed From Built-In</Badge>{/if}
			{/if}
			{#if dashboard.customized}
				<Badge tone="neutral">Customized for {dashboard.orgName ?? 'an organization'}</Badge>
				{#if dashboard.builtinUpdate}
					<Badge tone="warning">Newer built-in version available</Badge>
				{/if}
			{/if}
			{#if dashboard.portal}<Badge tone="info">In the client portal</Badge>{/if}
			{#if dashboard.currentVersion}
				<Badge tone="success">Version {dashboard.currentVersion} published</Badge>
			{/if}
			{#if dashboard.draftChanged && !unsaved}
				<Badge tone="warning">Draft not published</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			<Button
				variant="secondary"
				size="sm"
				href={resolve('/(app)/dashboards/[id]', { id: dashboard.id })}
			>
				<Eye size={15} /> View
			</Button>
			{#if tagging}
				<TagsButton
					tags={tagging.tags}
					allTags={tagging.allTags}
					canEdit
					{canManageTags}
					noun="dashboard"
				/>
			{/if}
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={dashboard.currentVersion}
				draftChanged={dashboard.draftChanged}
				{unsaved}
				canEdit
				ondiscard={discard}
				draftForm="draft-form"
				what="Everyone who sees the dashboard sees version {(dashboard.currentVersion ?? 0) +
					1} from then on."
				badges={false}
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if dashboard.builtin || dashboard.customized}
				<!-- Built-in dashboards can't be deleted: they go back to what Huxley ships,
				     and an organization's own version is removed. -->
				<button
					type="button"
					class={menuButton()}
					onclick={() => {
						close();
						resetOpen = true;
					}}
				>
					<RotateCcw size={15} /> Reset to Built-In…
				</button>
			{:else}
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
			{/if}
		{/snippet}
	</EditorHeader>

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
	>
		<div class="relative h-[70vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
			<div
				class="dashboard-canvas absolute inset-0 overflow-auto bg-surface-sunken"
				role="region"
				aria-label="Dashboard designer"
			>
				<div class="sticky top-0 z-20 flex flex-wrap justify-end gap-2 px-3 pt-3">
					<div class="w-40">
						<Select aria-label="Range" bind:value={range} options={RANGES} />
					</div>
					<div class="w-52">
						<Select
							aria-label="Numbers for"
							bind:value={numbersFor}
							options={[{ value: '', label: 'Everyone you can see' }, ...orgs]}
						/>
					</div>
					<Button variant="secondary" size="sm" onclick={refresh} disabled={loading}>
						<RefreshCw size={14} /> Refresh
					</Button>
				</div>
				<div class="min-w-[40rem] px-4 pt-3 pb-16 sm:px-6">
					{#if problem}
						<p class="mb-3 rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">
							{problem}
						</p>
					{/if}
					{#if spec.cells.length === 0}
						<p class="mb-3 text-sm text-fg-muted">
							An empty dashboard. Add a widget from the library, a one-off widget or text.
						</p>
					{/if}
					<GridCanvas bind:cells={spec.cells} bind:selected {rendered} {titleOf} />
				</div>
			</div>
		</div>
		<aside
			class="flex min-h-0 flex-col border-t border-border bg-surface lg:border-t-0 lg:border-l"
			aria-label="Side panel"
		>
			{#if selectedIndex >= 0}
				{#key selected}
					<CellPanel
						bind:cell={spec.cells[selectedIndex]}
						{library}
						{sources}
						{portalSources}
						onchange={() => {
							if (selected) spec.cells = settle(spec.cells, selected);
						}}
						onremove={remove}
						onclose={() => (selected = null)}
					/>
				{/key}
			{:else}
				<div class="min-h-0 flex-1 overflow-y-auto p-4">
					<div class="flex flex-col gap-5">
						<section class="flex flex-col gap-2">
							<h3 class={head}>Add</h3>
							<Button onclick={() => (picking = true)}>
								<ChartColumn size={15} /> Add From Library
							</Button>
							<Button onclick={addOneOff}><Plus size={15} /> Add a One-Off Widget</Button>
							<Button onclick={addText}><Type size={15} /> Add Text</Button>
							<Button onclick={() => (pickingPanel = true)}>
								<LayoutDashboard size={15} /> Add a Panel
							</Button>
							<p class="text-[12.5px] text-fg-muted">
								Drag a cell by its handle to move it and by its corner to resize it, or focus it and
								use the arrow keys (Shift to resize).
							</p>
						</section>
						<section class="flex flex-col gap-2">
							<h3 class={head}>Dashboard</h3>
							<Field label="Range it opens with" for="d-range">
								<Select id="d-range" bind:value={spec.range} options={RANGES} />
							</Field>
						</section>
						<section class="flex flex-col gap-2">
							<h3 class={head}>Where It Shows</h3>
							<form method="POST" action="?/details" use:enhance={keep} class="flex flex-col gap-2">
								<input type="hidden" name="name" value={dashboard.name} />
								<input type="hidden" name="description" value={dashboard.description ?? ''} />
								{#if dashboard.ownerUserId}
									<p class="text-[13px] text-fg-muted">Personal: only you see it.</p>
									{#if canShare}
										<input type="hidden" name="shared" value="on" />
										<Button type="submit" size="sm">Share With Its Organization</Button>
									{/if}
								{:else}
									<input type="hidden" name="portal" value={dashboard.portal ? '' : 'on'} />
									<p class="text-[13px] text-fg-muted">
										{dashboard.portal
											? 'Shown in the client portal, to client admins with their own company’s numbers.'
											: 'Not in the client portal.'}
									</p>
									<Button type="submit" size="sm">
										{dashboard.portal ? 'Take It Out of the Portal' : 'Show in the Client Portal'}
									</Button>
								{/if}
							</form>
							{#if versions[0]}
								<p class="text-[12.5px] text-fg-subtle">
									Version {versions[0].version}{versions[0].notes ? `: ${versions[0].notes}` : ''}
								</p>
							{/if}
						</section>
					</div>
				</div>
			{/if}
		</aside>
	</div>
</div>

<Dialog bind:open={picking} title="Add From the Library">
	<div class="flex flex-col gap-3">
		<div class="relative">
			<Search size={14} class="absolute top-2.5 left-2.5 text-fg-subtle" />
			<Input aria-label="Find a widget" class="pl-8" bind:value={pickQuery} />
		</div>
		{#if picks.length === 0}
			<p class="text-sm text-fg-muted">
				No published widgets here yet. Make one in Engine → Widgets.
			</p>
		{:else}
			<ul class="flex max-h-80 flex-col gap-1 overflow-y-auto" aria-label="Library widgets">
				{#each picks as w (w.key)}
					<li>
						<button
							type="button"
							class="flex w-full items-center justify-between gap-2 rounded-control px-2 py-1.5 text-left hover:bg-surface-sunken"
							onclick={() => addLibrary(w)}
						>
							<span class="font-medium text-fg">{w.name}</span>
							<span class="font-mono text-xs text-fg-muted">{w.key}</span>
						</button>
					</li>
				{/each}
			</ul>
		{/if}
	</div>
</Dialog>

<Dialog bind:open={pickingPanel} title="Add a Panel">
	<div class="flex flex-col gap-3">
		<p class="text-sm text-fg-muted">
			Panels show each person’s own work, as the home page does. They show on staff pages only, not
			in the client portal or downloads.
		</p>
		<ul class="flex flex-col gap-1" aria-label="Panels">
			{#each PANELS as p (p.value)}
				<li>
					<button
						type="button"
						class="flex w-full flex-col rounded-control px-2 py-1.5 text-left hover:bg-surface-sunken"
						onclick={() => addPanel(p)}
					>
						<span class="font-medium text-fg">{p.title}</span>
						<span class="text-xs text-fg-muted">{p.description}</span>
					</button>
				</li>
			{/each}
		</ul>
	</div>
</Dialog>

<VersionsDrawer
	bind:open={versionsOpen}
	name={dashboard.name}
	{versions}
	currentVersion={dashboard.currentVersion}
	hrefOf={(version) =>
		`${resolve('/(app)/dashboards/[id]', { id: dashboard.id })}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={dashboard.name} description={dashboard.description} />

<Dialog bind:open={deleteOpen} title="Delete This Dashboard?">
	<form method="POST" action="?/delete" use:enhance class="flex flex-col gap-4">
		<p class="text-sm text-fg-muted">
			{dashboard.name} and its versions are deleted. Its library widgets stay in the library.
		</p>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (deleteOpen = false)}>Cancel</Button>
			<Button type="submit" variant="danger">Delete</Button>
		</div>
	</form>
</Dialog>

<Dialog bind:open={resetOpen} title="Reset to the Built-In Dashboard?">
	<form method="POST" action="?/reset" use:enhance class="flex flex-col gap-4">
		{#if dashboard.customized}
			<p class="text-sm text-fg-muted">
				{dashboard.orgName ?? 'This organization'}'s own version of {dashboard.name} is removed, with
				its versions. People there and below see the version above them again: the built-in, or an organization's
				above theirs.
			</p>
		{:else}
			<p class="text-sm text-fg-muted">
				What Huxley ships for {dashboard.name} is published as the next version, with its name and description,
				for everyone who sees it. Earlier versions stay in its history, and its widgets are left as they
				are (reset each from Widgets).
			</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (resetOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Reset</Button>
		</div>
	</form>
</Dialog>

<style>
	.dashboard-canvas {
		background-image: radial-gradient(var(--color-border) 1px, transparent 1px);
		background-size: 20px 20px;
	}
</style>
