<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Plus } from '@lucide/svelte';
	import {
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let starting = $state(false);
	let versionId = $state('');
	let version = $derived(data.versions.find((v) => v.id === versionId));
	$effect(() => {
		if (starting && !versionId) versionId = data.versions[0]?.id ?? '';
	});

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists the active ones. */
	const STATUS_OPTIONS = [
		{ value: 'active', label: 'Active' },
		{ value: 'archived', label: 'Including Archived' }
	];
	let filtering = $derived(Boolean(data.filters.q || data.filters.orgId || data.filters.archived));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, org: undefined, archived: undefined });
	}
</script>

<PageTitle title="Compliance Programs" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Compliance Programs
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Each client's (and your own) compliance against the frameworks they follow.
			</p>
		</div>
		{#if data.canCreate}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (starting = true)}>
					<Plus size={16} /> Start a Program
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search programs"
			placeholder="Search programs and organizations"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.orgs.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				single
				options={data.orgs}
				selected={data.filters.orgId ? [data.filters.orgId] : []}
				onchange={(selected: string[]) => refilter({ org: selected[0] })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUS_OPTIONS}
			selected={[data.filters.archived ? 'archived' : 'active']}
			onchange={(selected: string[]) =>
				refilter({ archived: selected[0] === 'archived' ? 'on' : undefined })}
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

	{#if data.programs.length === 0}
		<EmptyState
			title={filtering ? 'No programs match' : 'No compliance programs yet'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Start one for a client, or for your MSP, and choose the frameworks it follows.'}
		/>
	{:else}
		<Card>
			<ul class="divide-y divide-border" aria-label="Programs">
				{#each data.programs as p (p.id)}
					<li class="flex flex-wrap items-center gap-4 py-3">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/compliance/programs/[id]', { id: p.id })}
								class="font-semibold text-fg hover:underline"
							>
								{p.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{p.orgName}{#if p.status === 'archived'}
									· archived{/if}
							</p>
						</div>
						<div class="flex flex-wrap gap-4">
							{#each p.frameworks as f (f.versionId)}
								<div
									class="w-44 text-sm"
									title="{f.posture.met} met, {f.posture.partial} partly met, of {f.posture
										.applicable}"
								>
									<div class="flex justify-between text-fg-muted">
										<span class="truncate">{f.frameworkName}</span>
										<span class="font-semibold text-fg">{f.posture.score}%</span>
									</div>
									<div
										class="mt-1 h-1.5 overflow-hidden rounded-full bg-surface-sunken"
										role="presentation"
									>
										<div
											class="h-full rounded-full bg-accent"
											style="width: {f.posture.score}%"
										></div>
									</div>
								</div>
							{:else}
								<span class="text-xs text-fg-subtle">No frameworks yet</span>
							{/each}
						</div>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={starting} title="Start a Compliance Program">
	<form
		id="program-form"
		method="POST"
		action="?/create"
		class="grid gap-3"
		use:enhance={toasted()}
	>
		<Field label="For" for="program-org">
			<Select id="program-org" name="orgId" options={data.orgs} />
		</Field>
		<Field label="Name" for="program-name">
			<Input
				id="program-name"
				name="name"
				required
				maxlength={200}
				placeholder="HIPAA compliance"
			/>
		</Field>
		{#if data.versions.length > 0}
			<Field label="Framework" for="program-version" hint="You can add more later.">
				<Select
					id="program-version"
					name="versionId"
					bind:value={versionId}
					options={[
						{ value: '', label: 'None yet' },
						...data.versions.map((v) => ({ value: v.id, label: v.label }))
					]}
				/>
			</Field>
			{#if version && version.profiles.length > 0}
				<Field label="Profile" for="program-profile" hint="Requirements outside it won't apply.">
					<Select
						id="program-profile"
						name="profileId"
						options={[
							{ value: '', label: 'Every requirement' },
							...version.profiles.map((p) => ({ value: p.id, label: p.name }))
						]}
					/>
				</Field>
			{/if}
		{/if}
		<Field label="Description" for="program-description">
			<Input id="program-description" name="description" maxlength={4000} />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (starting = false)}>Cancel</Button>
		<Button type="submit" form="program-form" variant="primary">Start It</Button>
	{/snippet}
</Dialog>
