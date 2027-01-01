<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { Button, EmptyState, Select, Table, Th, TableView } from '@usehuxley/ui';
	import { Code2, Plus, Search } from '@lucide/svelte';
	import StoryRow from '#lib/dev/StoryRow.svelte';
	import { STORY_TYPES } from '#lib/dev/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	// svelte-ignore state_referenced_locally
	let query = $state(data.filter.q);

	function set(key: string, value: string) {
		const url = new URL(page.url.href);
		if (value) url.searchParams.set(key, value);
		else url.searchParams.delete(key);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, new filters
		void goto(`${url.pathname}${url.search}`, { reset: false });
	}
	const any = (label: string) => ({ value: '', label });
	let filtered = $derived(
		[...page.url.searchParams.keys()].some((k) =>
			['q', 'state', 'epic', 'iteration', 'owner', 'label', 'type', 'archived'].includes(k)
		)
	);

	const storyView = new TableView(() => data.stories, {
		story: (story) => story.title,
		state: (story) => story.stateName,
		owners: (story) => data.refs.people.find((p) => p.id === story.ownerIds[0])?.name,
		for: (story) => (story.forClient ? story.orgName : 'Internal'),
		points: (story) => story.estimate
	});
</script>

<PageTitle title="Stories · Development" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="development"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Stories</h1>
			<p class="mt-1 text-sm text-fg-muted">Features, bugs and chores, internal or for clients.</p>
		</div>
		{#if data.canWrite}
			<Button variant="primary" href="/dev/stories/new"><Plus size={16} /> New Story</Button>
		{/if}
	</header>

	<div class="flex flex-wrap items-center gap-2">
		<form
			class="relative min-w-0 flex-1 sm:max-w-xs"
			role="search"
			onsubmit={(e) => {
				e.preventDefault();
				set('q', query.trim());
			}}
		>
			<label class="sr-only" for="story-search">Search stories</label>
			<Search
				size={16}
				class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-subtle"
			/>
			<input
				id="story-search"
				type="search"
				bind:value={query}
				placeholder="Title or DEV-number"
				class="h-9 w-full rounded-control border border-border bg-bg pr-2.5 pl-8 text-sm text-fg placeholder:text-fg-subtle"
			/>
		</form>
		<div class="w-36">
			<Select
				aria-label="Type"
				value={data.filter.storyType ?? ''}
				onchange={(e: Event) => set('type', (e.currentTarget as HTMLSelectElement).value)}
				options={[any('All types'), ...STORY_TYPES.map((t) => ({ ...t }))]}
			/>
		</div>
		<div class="w-40">
			<Select
				aria-label="State"
				value={data.filter.stateId ?? ''}
				onchange={(e: Event) => set('state', (e.currentTarget as HTMLSelectElement).value)}
				options={[
					any('All states'),
					...data.refs.states.map((s) => ({ value: s.id, label: s.name }))
				]}
			/>
		</div>
		{#if data.refs.epics.length}
			<div class="w-44">
				<Select
					aria-label="Epic"
					value={data.filter.epicId ?? ''}
					onchange={(e: Event) => set('epic', (e.currentTarget as HTMLSelectElement).value)}
					options={[
						any('All epics'),
						...data.refs.epics.map((x) => ({ value: x.id, label: x.name }))
					]}
				/>
			</div>
		{/if}
		{#if data.refs.iterations.length}
			<div class="w-44">
				<Select
					aria-label="Iteration"
					value={data.filter.iterationId ?? ''}
					onchange={(e: Event) => set('iteration', (e.currentTarget as HTMLSelectElement).value)}
					options={[
						any('All iterations'),
						...data.refs.iterations.map((x) => ({ value: x.id, label: x.name }))
					]}
				/>
			</div>
		{/if}
		<label class="flex items-center gap-2 text-sm text-fg">
			<input
				type="checkbox"
				checked={data.filter.ownerId === 'me'}
				onchange={(e) => set('owner', e.currentTarget.checked ? 'me' : '')}
			/>
			Mine
		</label>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input
				type="checkbox"
				checked={data.filter.archived}
				onchange={(e) => set('archived', e.currentTarget.checked ? '1' : '')}
			/>
			Archived
		</label>
	</div>

	{#if data.stories.length === 0}
		<EmptyState
			title={filtered ? 'No stories match' : 'No stories yet'}
			description={filtered
				? 'Try other filters.'
				: 'Stories are the features, bugs and chores your team builds.'}
		>
			{#snippet icon()}<Code2 size={20} />{/snippet}
		</EmptyState>
	{:else}
		<Table view={storyView} noun="stories">
			<thead>
				<tr>
					<Th sort="story">Story</Th>
					<Th sort="state">State</Th>
					<Th sort="owners" class="hidden lg:table-cell">Owners</Th>
					<Th sort="for" class="hidden md:table-cell">For</Th>
					<Th sort="points" align="right">Points</Th>
				</tr>
			</thead>
			<tbody>
				{#each storyView.shown as story (story.id)}
					<StoryRow {story} refs={data.refs} />
				{/each}
			</tbody>
		</Table>
	{/if}
</div>
