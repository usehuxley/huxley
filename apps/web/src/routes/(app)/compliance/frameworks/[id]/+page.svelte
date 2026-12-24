<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Link2 } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let mapping = $state<{ id: string; ref: string } | null>(null);
	let mapOpen = $state(false);
	let removing = $state(false);
	let controlId = $state('');

	function startMap(r: { id: string; ref: string }) {
		mapping = r;
		controlId = data.controls[0]?.id ?? '';
		mapOpen = true;
	}
	let mappedPct = $derived(
		data.version.assessableCount > 0
			? Math.round((data.version.mappedCount / data.version.assessableCount) * 100)
			: 0
	);
</script>

<PageTitle title={data.framework.name} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<a href={resolve('/(app)/compliance/frameworks')} class="text-sm text-fg-muted hover:text-fg">
				Frameworks
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				{data.framework.name}
				<span class="font-semibold text-fg-muted">{data.version.version}</span>
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				{data.version.mappedCount} of {data.version.assessableCount} requirements mapped to controls ({mappedPct}%).
				{#if data.framework.publisher}Published by {data.framework.publisher}.{/if}
			</p>
		</div>
		<div class="ml-auto flex flex-wrap items-center gap-2">
			{#if data.framework.versions.length > 1}
				<form method="GET" class="flex items-center gap-2">
					<label for="version" class="sr-only">Version</label>
					<Select
						id="version"
						name="version"
						value={data.version.id}
						options={data.framework.versions.map((v) => ({
							value: v.id,
							label: `${v.version}${v.current ? ' (current)' : ''}`
						}))}
					/>
					<Button type="submit">Show</Button>
				</form>
			{/if}
			{#if data.canManage && !data.version.current}
				<form method="POST" action="?/makeCurrent" use:enhance={toasted()}>
					<input type="hidden" name="versionId" value={data.version.id} />
					<Button type="submit">Make Current</Button>
				</form>
			{/if}
			{#if data.canManage}
				<Button variant="danger" onclick={() => (removing = true)}>Remove</Button>
			{/if}
		</div>
	</div>

	{#if data.framework.description || data.framework.licence}
		<div class="text-sm text-fg-muted">
			{#if data.framework.description}<p>{data.framework.description}</p>{/if}
			{#if data.framework.licence}<p class="mt-1 text-xs text-fg-subtle">
					{data.framework.licence}
					{#if data.framework.url}
						<!-- eslint-disable svelte/no-navigation-without-resolve -->
						<a
							href={data.framework.url}
							class="underline"
							rel="noreferrer noopener"
							target="_blank"
						>
							Source
						</a>
						<!-- eslint-enable svelte/no-navigation-without-resolve -->
					{/if}
				</p>{/if}
		</div>
	{/if}

	<form method="GET" class="flex flex-wrap items-center gap-2">
		<input type="hidden" name="version" value={data.version.id} />
		<label for="q" class="sr-only">Search requirements</label>
		<Input id="q" name="q" value={data.filters.q} placeholder="Search requirements" />
		{#if data.version.profiles.length > 0}
			<label for="profile" class="sr-only">Profile</label>
			<Select
				id="profile"
				name="profile"
				value={data.filters.profileId}
				options={[
					{ value: '', label: 'Every requirement' },
					...data.version.profiles.map((p) => ({
						value: p.id,
						label: `${p.name} (${p.requirementCount})`
					}))
				]}
			/>
		{/if}
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="unmapped" checked={data.filters.unmapped} /> Only unmapped
		</label>
		<Button type="submit">Show</Button>
		<a
			href={resolve('/(app)/compliance/frameworks/[id]', { id: data.framework.id })}
			class="text-sm text-fg-muted hover:text-fg"
		>
			Clear
		</a>
	</form>

	{#if data.requirements.length === 0}
		<EmptyState title="Nothing matches" description="Try another search, or clear the filters." />
	{:else}
		<Card>
			<ol class="divide-y divide-border" aria-label="Requirements">
				{#each data.requirements as r (r.id)}
					<li
						class="flex flex-wrap items-start gap-3 py-2.5"
						style="padding-left: {Math.min(r.depth, 6) * 1.25}rem"
					>
						<div class="min-w-0 flex-1">
							{#if r.assessable}
								<a
									href={resolve('/(app)/compliance/requirements/[id]', { id: r.id })}
									class="font-mono text-sm font-semibold text-fg hover:underline"
								>
									{r.ref}
								</a>
								{#if r.title}<span class="ml-1 text-sm font-medium text-fg">{r.title}</span>{/if}
								{#if r.statement}
									<p class="mt-0.5 line-clamp-3 text-sm whitespace-pre-line text-fg-muted">
										{r.statement}
									</p>
								{/if}
							{:else}
								<p class="font-semibold text-fg">
									<span class="font-mono text-sm">{r.ref}</span>
									{#if r.title}{r.title}{/if}
									{#if r.kind}<span class="ml-1 text-xs font-normal text-fg-subtle">
											{r.kind}
										</span>{/if}
								</p>
								{#if r.statement && r.depth === 0}
									<p class="mt-0.5 line-clamp-2 text-sm text-fg-muted">{r.statement}</p>
								{/if}
							{/if}
						</div>
						{#if r.assessable}
							<div class="flex flex-wrap items-center justify-end gap-1.5">
								{#each r.controls as c (c.id)}
									<a href={resolve('/(app)/compliance/controls/[id]', { id: c.id })}>
										<Badge tone="success">{c.ref}</Badge>
									</a>
								{/each}
								{#if data.canManage && data.controls.length > 0}
									<Button
										size="sm"
										onclick={() => startMap(r)}
										aria-label="Map {r.ref} to a control"
									>
										<Link2 size={14} /> Map
									</Button>
								{/if}
							</div>
						{/if}
					</li>
				{/each}
			</ol>
		</Card>
	{/if}
</div>

<Dialog
	bind:open={mapOpen}
	title={mapping ? `Map ${mapping.ref} to a Control` : 'Map to a Control'}
	description="The control then counts towards this requirement, in every program that uses this framework."
>
	<form
		id="map-form"
		method="POST"
		action="?/mapControl"
		use:enhance={toasted(() => (mapOpen = false))}
	>
		<input type="hidden" name="requirementIds" value={mapping?.id ?? ''} />
		<Field label="Control" for="map-control">
			<Select
				id="map-control"
				name="controlId"
				bind:value={controlId}
				options={data.controls.map((c) => ({ value: c.id, label: `${c.ref} · ${c.name}` }))}
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (mapOpen = false)}>Cancel</Button>
		<Button type="submit" form="map-form" variant="primary">Map It</Button>
	{/snippet}
</Dialog>

<Dialog
	bind:open={removing}
	title="Remove {data.framework.name}?"
	description="Every version goes, with the control mappings to it. Frameworks compliance programs use can't be removed."
>
	<form id="remove-form" method="POST" action="?/remove" use:enhance={toasted()}></form>
	{#snippet footer()}
		<Button onclick={() => (removing = false)}>Cancel</Button>
		<Button type="submit" form="remove-form" variant="danger">Remove It</Button>
	{/snippet}
</Dialog>
