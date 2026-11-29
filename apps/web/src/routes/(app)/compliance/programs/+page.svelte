<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let starting = $state(false);
	let versionId = $state('');
	let version = $derived(data.versions.find((v) => v.id === versionId));
	$effect(() => {
		if (starting && !versionId) versionId = data.versions[0]?.id ?? '';
	});
</script>

<svelte:head>
	<title>Compliance programs · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Compliance programs
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Each client's (and your own) compliance against the frameworks they follow.
			</p>
		</div>
		<div class="ml-auto flex items-center gap-3">
			<form method="GET" class="flex items-center gap-2">
				<label class="flex items-center gap-2 text-sm text-fg">
					<input
						type="checkbox"
						name="archived"
						checked={data.archived}
						onchange={(e) => e.currentTarget.form?.requestSubmit()}
					/> Include archived
				</label>
			</form>
			{#if data.canCreate}
				<Button variant="primary" onclick={() => (starting = true)}>
					<Plus size={16} /> Start a program
				</Button>
			{/if}
		</div>
	</div>

	{#if data.programs.length === 0}
		<EmptyState
			title="No compliance programs yet"
			description="Start one for a client, or for your MSP, and choose the frameworks it follows."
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

<Dialog bind:open={starting} title="Start a compliance program">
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
		<Button type="submit" form="program-form" variant="primary">Start it</Button>
	{/snippet}
</Dialog>
