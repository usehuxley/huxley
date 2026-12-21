<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { CircleDot, UserRound } from '@lucide/svelte';
	import { Badge, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const STATUS: Record<string, string> = {
		preparing: 'Preparing',
		ready: 'Ready',
		delivered: 'Delivered',
		cancelled: 'Cancelled'
	};
	const tone = (s: string) => (s === 'ready' ? 'success' : s === 'preparing' ? 'info' : 'neutral');

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists those coming up (being prepared or ready). */
	const SHOW_OPTIONS = [
		{ value: 'upcoming', label: 'Upcoming' },
		{ value: 'all', label: 'Including Delivered' }
	];
	let filtering = $derived(Boolean(data.filters.q || data.filters.mine || data.filters.all));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, mine: undefined, all: undefined });
	}
</script>

<PageTitle title="Business Reviews" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Business Reviews
		</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			QBRs, EBRs and security reviews. The cadence prepares them ahead of time; start one by hand
			from a client's advisory page.
		</p>
	</div>
	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search business reviews"
			placeholder="Search titles and clients"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Owner"
			icon={UserRound}
			single
			options={[{ value: 'on', label: 'Me' }]}
			selected={data.filters.mine ? ['on'] : []}
			onchange={(selected: string[]) => refilter({ mine: selected[0] })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={SHOW_OPTIONS}
			selected={[data.filters.all ? 'all' : 'upcoming']}
			onchange={(selected: string[]) => refilter({ all: selected[0] === 'all' ? 'on' : undefined })}
		/>
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>
	<Card>
		{#if data.reviews.length === 0}
			<EmptyState
				title="No reviews"
				description={data.filters.q
					? 'Try another search, or clear the filters.'
					: data.filters.all
						? 'Nothing matches.'
						: 'Nothing coming up matches.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Business reviews">
				{#each data.reviews as r (r.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/advisory/business-reviews/[id]', { id: r.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{r.title}
							</a>
							<p class="text-xs text-fg-subtle">
								{r.orgName} · {r.templateName}{#if r.ownerName}
									· {r.ownerName}{/if}
								{#if r.meetingAt}
									· meeting {new Date(r.meetingAt).toLocaleString()}{:else if r.dueOn}
									· due {r.dueOn}{/if}
							</p>
						</div>
						<Badge tone={tone(r.status)}>{STATUS[r.status]}</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
