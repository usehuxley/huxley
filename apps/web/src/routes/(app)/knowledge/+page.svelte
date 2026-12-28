<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import { BookOpen, CircleDot, FileText, Folder, Plus, Sparkles, Tags } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { STATUS_LABELS, statusTone } from '#lib/kb/form.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let packMessage = $derived(form && 'packMessage' in form ? (form.packMessage ?? null) : null);

	const withParams = (changes: Record<string, string | number | undefined>) => {
		const params = new SvelteURLSearchParams(page.url.search);
		for (const [key, value] of Object.entries(changes)) {
			if (value === undefined || value === '') params.delete(key);
			else params.set(key, String(value));
		}
		const query = params.toString();
		return `${resolve('/(app)/knowledge')}${query ? `?${query}` : ''}`;
	};
	const when = (v: string) => new Date(v).toLocaleDateString();

	// Search and filters are in the address: the server searches and pages.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	const one = (value: string) => (value ? [value] : []);
	const pickOne = (key: string) => (selected: string[]) => refilter({ [key]: selected[0] });
	const STATUS_OPTIONS = Object.entries(STATUS_LABELS).map(([value, label]) => ({ value, label }));
	let filtering = $derived(Boolean(data.q || data.categoryId || data.status));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, category: undefined, status: undefined });
	}
</script>

<PageTitle title="Knowledge" />

<div class="flex flex-col">
	{#if packMessage || data.setup.packs.some((p) => !p.active)}
		<div class="mb-4 flex flex-col gap-2">
			<ModulePacksBanner
				module="knowledge"
				packs={data.setup.packs}
				canInstall={data.setup.canInstall}
				message={packMessage}
			/>
		</div>
	{/if}
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Knowledge</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				How-tos, fixes and client documentation, reviewed before they're published.
			</p>
		</div>
		<div class="ml-auto flex flex-wrap items-center gap-2">
			{#if data.canPublish}
				<Button href={resolve('/(app)/knowledge/categories')} variant="secondary">
					<Tags size={16} /> Categories
				</Button>
			{/if}
			{#if data.canWrite}
				<Button href={resolve('/(app)/knowledge/templates')} variant="secondary">
					<FileText size={16} /> Templates
				</Button>
				<Button href={resolve('/(app)/knowledge/new')} variant="primary">
					<Plus size={16} /> New Article
				</Button>
			{/if}
		</div>
	</div>

	<div class="mb-2.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search articles"
			placeholder="Search titles, tags and text"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Category"
			icon={Folder}
			single
			options={data.categories.map((c) => ({ value: c.id, label: c.name }))}
			selected={one(data.categoryId)}
			onchange={pickOne('category')}
		/>
		{#if data.canWrite}
			<FilterMenu
				label="Status"
				icon={CircleDot}
				single
				options={STATUS_OPTIONS}
				selected={one(data.status)}
				onchange={pickOne('status')}
			/>
		{/if}
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
		<div class="ml-auto">
			<Button
				href={query.trim()
					? `${resolve('/(app)/knowledge/meaning')}?q=${encodeURIComponent(query.trim())}`
					: resolve('/(app)/knowledge/meaning')}
				size="sm"
				variant="ghost"
				title="Find articles about the same thing, in other words"
			>
				<Sparkles size={15} /> By Meaning
			</Button>
		</div>
	</div>

	<Card>
		{#if data.articles.length === 0}
			<EmptyState
				title={filtering ? 'No articles match' : 'No articles yet'}
				description={filtering
					? 'Try another search, or clear the filters.'
					: data.canWrite
						? 'Write the first one: a fix you keep explaining is a good start.'
						: 'Nothing has been published here yet.'}
			>
				{#snippet icon()}<BookOpen size={20} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Articles">
				{#each data.articles as a (a.id)}
					<li class="flex flex-col gap-1 py-3 first:pt-0 last:pb-0">
						<div class="flex flex-wrap items-center gap-2">
							<a
								class="font-medium text-fg hover:underline"
								href={resolve('/(app)/knowledge/[id]', { id: a.id })}
							>
								{a.title}
							</a>
							{#if data.canWrite}
								<Badge tone={statusTone(a.status)}>{STATUS_LABELS[a.status] ?? a.status}</Badge>
								{#if a.status === 'draft' && a.publishedRevision}
									<Badge>Published earlier</Badge>
								{/if}
							{/if}
						</div>
						{#if a.snippet}
							<!-- eslint-disable svelte/no-at-html-tags -- ts_headline output: escaped text with <b> marks -->
							<p class="text-sm text-fg-muted [&_b]:font-semibold [&_b]:text-fg">
								{@html a.snippet}
							</p>
							<!-- eslint-enable svelte/no-at-html-tags -->
						{/if}
						<p class="text-xs text-fg-subtle">
							{a.orgName}{a.categoryName ? ` · ${a.categoryName}` : ''}{a.tags.length
								? ` · ${a.tags.join(', ')}`
								: ''} · updated {when(a.updatedAt)}
						</p>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	{#if data.pages > 1}
		<div class="mt-3 flex items-center justify-between text-sm text-fg-muted">
			<span>Page {data.page} of {data.pages} · {data.total} articles</span>
			<div class="flex gap-2">
				{#if data.page > 1}
					<!-- eslint-disable svelte/no-navigation-without-resolve -- this page with a new query -->
					<Button href={withParams({ page: data.page - 1 })} size="sm">Previous</Button>
				{/if}
				{#if data.page < data.pages}
					<Button href={withParams({ page: data.page + 1 })} size="sm">Next</Button>
					<!-- eslint-enable svelte/no-navigation-without-resolve -->
				{/if}
			</div>
		</div>
	{/if}
</div>
