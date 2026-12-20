<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, EmptyState, toast } from '@usehuxley/ui';
	import { Layers, Plus } from '@lucide/svelte';
	import EpicFields from '#lib/dev/EpicFields.svelte';
	import Progress from '#lib/dev/Progress.svelte';
	import { epicStateLabel } from '#lib/dev/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let open = $state(false);
	const person = (id?: string | null) =>
		(id && data.refs.people.find((p) => p.id === id)?.name) || null;
	const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
</script>

<PageTitle title="Epics · Development" />

<div class="flex flex-col gap-5">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Epics</h1>
			<p class="mt-1 text-sm text-fg-muted">Bigger pieces of work, made of stories.</p>
		</div>
		{#if data.canWrite}
			<Button variant="primary" onclick={() => (open = true)}><Plus size={16} /> New Epic</Button>
		{/if}
	</header>

	{#if data.epics.length === 0}
		<EmptyState title="No epics yet" description="Group stories into an epic to see its progress.">
			{#snippet icon()}<Layers size={20} />{/snippet}
		</EmptyState>
	{:else}
		<ul class="grid gap-3 md:grid-cols-2 xl:grid-cols-3" aria-label="Epics">
			{#each data.epics as epic (epic.id)}
				<li class="flex flex-col gap-3 rounded-card border border-border bg-surface p-4">
					<div class="flex items-start justify-between gap-2">
						<a
							href={resolve('/(app)/dev/epics/[id]', { id: epic.id })}
							class="font-medium text-fg hover:underline"
						>
							{epic.name}
						</a>
						<span
							class="flex-none rounded px-1.5 py-0.5 text-[11px] font-semibold {epic.state ===
							'done'
								? 'bg-success/12 text-success'
								: epic.state === 'in_progress'
									? 'bg-accent/12 text-accent'
									: 'bg-surface-sunken text-fg-muted'}"
						>
							{epicStateLabel(epic.state)}
						</span>
					</div>
					<Progress {...epic} />
					<p class="text-xs text-fg-subtle">
						{epic.orgName}{#if person(epic.ownerUserId)}
							· {person(epic.ownerUserId)}{/if}{#if epic.deadline}
							· due {dateFormat.format(new Date(`${epic.deadline}T00:00`))}{/if}
					</p>
				</li>
			{/each}
		</ul>
	{/if}
</div>

<Dialog bind:open title="New Epic">
	<form
		method="POST"
		action="?/create"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				if (result.type === 'failure') {
					const failed = result.data as { message?: string } | undefined;
					toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
				}
				await update();
			}}
	>
		<EpicFields people={data.refs.people} orgs={data.refs.orgs} />
		<div class="flex justify-end gap-2">
			<Button onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create Epic</Button>
		</div>
	</form>
</Dialog>
