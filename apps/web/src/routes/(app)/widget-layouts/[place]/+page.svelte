<!--
	Widgets on a page (ADR-134): the home page, client pages or the portal's
	home page, laid out on the dashboard grid for an organization (and those
	below it that set none). Saving makes it live at once; there's no draft.
-->
<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { untrack } from 'svelte';
	import { ChartColumn, Plus, RefreshCw, Search, Type } from '@lucide/svelte';
	import { Button, Dialog, Input, Select } from '@usehuxley/ui';
	import CellPanel from '#lib/dashboards/designer/CellPanel.svelte';
	import GridCanvas from '#lib/dashboards/designer/GridCanvas.svelte';
	import {
		full,
		newId,
		nextSpot,
		settle,
		type Cell,
		type DashboardSpec,
		type LibraryWidget,
		type RenderedCell
	} from '#lib/dashboards/grid.ts';
	import { RANGES } from '#lib/dashboards/spec.ts';
	import { toastMessages } from '#lib/library/editor.svelte.ts';
	import { defaultSize, newSpec } from '#lib/widgets/spec.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	toastMessages(() => form);

	const TITLES = {
		home: 'Home Page Widgets',
		company: 'Client Page Widgets',
		portal: 'Portal Home Widgets'
	} as const;
	const ABOUT = {
		home: 'Everyone whose home organization is here or below sees these on their home page, each widget with their own numbers.',
		company:
			'Each client’s page here and below shows these, each widget limited to that client and to what the viewer may see.',
		portal:
			'Client admins see these on their portal’s home page, with their own company’s numbers. Only library widgets published for the portal can be placed.'
	} as const;

	const saved = (): DashboardSpec =>
		full(
			form && 'spec' in form && typeof form.spec === 'string'
				? (JSON.parse(form.spec) as DashboardSpec)
				: (data.found.layout?.spec ?? { range: 'last_30_days', cells: [] })
		);
	let spec = $state<DashboardSpec>(untrack(saved));
	// A save or another organization: start again from what's saved.
	let loadedFor = $state(untrack(() => `${data.orgId}:${data.found.layout?.updatedAt ?? ''}`));
	$effect(() => {
		const now = `${data.orgId}:${data.found.layout?.updatedAt ?? ''}`;
		if (now !== loadedFor) {
			loadedFor = now;
			spec = saved();
		}
	});
	let specJson = $derived(JSON.stringify(spec));
	let unsaved = $derived(
		specJson !==
			JSON.stringify(full(data.found.layout?.spec ?? { range: 'last_30_days', cells: [] }))
	);
	let library = $derived([
		...data.available,
		...Object.values(data.found.library).filter((w) => !data.available.some((a) => a.key === w.key))
	]);
	const titleOf = (c: Cell) =>
		c.title ||
		(c.widget ? (library.find((w) => w.key === c.widget)?.name ?? c.widget) : '') ||
		(c.text ? (c.text.heading ?? 'Text') : 'Widget');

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
					orgId: data.orgId,
					spec,
					numbersFor: data.place === 'home' ? null : data.orgId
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
	let picking = $state(false);
	let pickQuery = $state('');
	let picks = $derived(
		data.available.filter((w) =>
			`${w.name} ${w.key}`.toLowerCase().includes(pickQuery.trim().toLowerCase())
		)
	);
	function addLibrary(w: LibraryWidget) {
		add({ widget: w.key }, w.spec.size ?? defaultSize(w.spec.visual.type));
		picking = false;
	}

	function pickOrg(org: string) {
		const url = new URL(page.url.href);
		url.searchParams.set('org', org);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, another organization
		void goto(url);
	}
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });
	const head = 'text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase';
</script>

<PageTitle title={TITLES[data.place]} />

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<header
		class="flex flex-wrap items-center gap-x-5 gap-y-3 border-b border-border bg-surface px-4 py-3 md:px-[18px]"
	>
		<div class="min-w-0 flex-[1_1_22rem]">
			<h1 class="text-[21px] leading-tight font-extrabold tracking-tight text-fg">
				{TITLES[data.place]}
			</h1>
			<p class="text-[13px] text-fg-muted">{ABOUT[data.place]}</p>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<div class="w-56">
				<Select
					aria-label="Organization"
					value={data.orgId}
					options={data.orgs}
					onchange={(e: Event) => pickOrg((e.currentTarget as HTMLSelectElement).value)}
				/>
			</div>
			{#if data.found.here}
				<form method="POST" action="?/clear" use:enhance={keep}>
					<input type="hidden" name="orgId" value={data.orgId} />
					<Button type="submit" variant="ghost" size="sm">Use the One Above</Button>
				</form>
			{/if}
			{#if unsaved}
				<Button
					variant="ghost"
					size="sm"
					onclick={() => (spec = full(data.found.layout?.spec ?? { cells: [] }))}
				>
					Discard
				</Button>
			{/if}
			<form method="POST" action="?/save" use:enhance={keep}>
				<input type="hidden" name="orgId" value={data.orgId} />
				<input type="hidden" name="spec" value={specJson} />
				<Button type="submit" variant="primary" size="sm" disabled={!unsaved && data.found.here}>
					Save
				</Button>
			</form>
		</div>
	</header>

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
	>
		<div class="relative h-[70vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
			<div
				class="layout-canvas absolute inset-0 overflow-auto bg-surface-sunken"
				role="region"
				aria-label="Page widgets designer"
			>
				<div class="sticky top-0 z-20 flex flex-wrap justify-end gap-2 px-3 pt-3">
					<Button variant="secondary" size="sm" onclick={refresh} disabled={loading}>
						<RefreshCw size={14} /> Refresh
					</Button>
				</div>
				<div class="min-w-[40rem] px-4 pt-3 pb-16 sm:px-6">
					{#if data.found.layout && !data.found.here}
						<p class="mb-3 text-[13px] text-fg-muted" role="status">
							This organization uses the layout set at {data.found.layout.orgName}. Saving makes one
							just for it (and the organizations below it).
						</p>
					{/if}
					{#if problem}
						<p class="mb-3 rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">
							{problem}
						</p>
					{/if}
					{#if spec.cells.length === 0}
						<p class="mb-3 text-sm text-fg-muted">No widgets yet.</p>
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
						sources={data.sources}
						portalSources={data.portalSources}
						onchange={() => {
							if (selected) spec.cells = settle(spec.cells, selected);
						}}
						onremove={() => {
							spec.cells = spec.cells.filter((c) => c.id !== selected);
							selected = null;
						}}
						onclose={() => (selected = null)}
					/>
				{/key}
			{:else}
				<div class="flex flex-col gap-5 p-4">
					<section class="flex flex-col gap-2">
						<h3 class={head}>Add</h3>
						<Button onclick={() => (picking = true)}>
							<ChartColumn size={15} /> Add From Library
						</Button>
						{#if data.place !== 'portal'}
							<Button
								onclick={() => {
									const first = data.sources.find((s) => s.key === 'tickets') ?? data.sources[0];
									add(
										{ title: 'New widget', inline: newSpec(first?.key ?? 'runs') },
										{ w: 3, h: 2 }
									);
								}}
							>
								<Plus size={15} /> Add a One-Off Widget
							</Button>
						{/if}
						<Button onclick={() => add({ text: { heading: 'A heading' } }, { w: 12, h: 1 })}>
							<Type size={15} /> Add Text
						</Button>
					</section>
					<section class="flex flex-col gap-2">
						<h3 class={head}>Range</h3>
						<Select aria-label="Range it shows" bind:value={spec.range} options={RANGES} />
					</section>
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
				{data.place === 'portal'
					? 'No widgets are published for the portal here. Tick “May show in the client portal” on a widget.'
					: 'No published widgets here yet. Make one in Engine → Widgets.'}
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

<style>
	.layout-canvas {
		background-image: radial-gradient(var(--color-border) 1px, transparent 1px);
		background-size: 20px 20px;
	}
</style>
