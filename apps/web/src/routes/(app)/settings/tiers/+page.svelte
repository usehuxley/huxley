<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { ArrowDown, ArrowUp, Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	type Tier = (typeof data.tiers)[number];
	let editing: Tier | null = $state(null);
	let open = $state(false);
	let creating = $state(false);
	let createError = $state('');
	let owner = $state('');
	$effect(() => {
		if (!owner && data.providers.length > 0) owner = data.providers[0].value;
	});

	const orgName = (id: string) =>
		data.providers.find((p) => p.value === id)?.label ?? 'Organization';
	/** Each organization's tiers, in order. */
	let groups = $derived.by(() => {
		const byOrg: Record<string, Tier[]> = {};
		for (const tier of data.tiers) (byOrg[tier.orgId] ??= []).push(tier);
		return Object.entries(byOrg).map(([orgId, tiers]) => ({ orgId, tiers }));
	});
	/** Queues a tier of `orgId` can use (its own; the API also allows those above). */
	const queuesOf = (orgId: string) => [
		{ value: '', label: 'No queue (keep the ticket’s)' },
		...data.queues.filter((q) => q.orgId === orgId)
	];
	const teamOptions = $derived([{ value: '', label: 'No team' }, ...data.teams]);

	function edit(tier: Tier) {
		editing = tier;
		open = true;
	}

	/** The ids of an organization's tiers with `index` moved by `by`. */
	function moved(tiers: Tier[], index: number, by: number): string[] {
		const ids = tiers.map((t) => t.id);
		const [id] = ids.splice(index, 1);
		ids.splice(index + by, 0, id);
		return ids;
	}

	function startCreate() {
		createError = '';
		creating = true;
	}

	/** Creating: errors stay in the dialog; on success it closes. */
	const created: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: 'Tier added.', tone: 'success' });
				creating = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				createError = failed?.message ?? 'Something went wrong.';
			}
		};

	const done =
		(message: string, after?: () => void): SubmitFunction =>
		({ formElement }) =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				formElement.reset();
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Support Tiers · Settings" />

{#snippet fields(prefix: string, orgId: string, tier: Tier | null)}
	<Field label="Name" for="{prefix}-name">
		<Input
			id="{prefix}-name"
			name="name"
			required
			maxlength={100}
			value={tier?.name ?? ''}
			placeholder="e.g. Tier 2"
		/>
	</Field>
	<div class="grid gap-4 sm:grid-cols-2">
		<Field label="Queue" for="{prefix}-queue" hint="Where escalated tickets go.">
			<Select
				id="{prefix}-queue"
				name="queueId"
				value={tier?.queueId ?? ''}
				options={queuesOf(orgId)}
			/>
		</Field>
		<Field label="Team" for="{prefix}-team" hint="Who escalated tickets are assigned to.">
			<Select id="{prefix}-team" name="teamId" value={tier?.teamId ?? ''} options={teamOptions} />
		</Field>
	</div>
	<Field label="Description" for="{prefix}-description">
		<Input
			id="{prefix}-description"
			name="description"
			maxlength={2000}
			value={tier?.description ?? ''}
		/>
	</Field>
{/snippet}

<div class="flex flex-col gap-6">
	<Card
		title="Support Tiers"
		description="Escalating a ticket moves it up one tier: to that tier's queue and team, with nobody assigned. A ticket is at the tier it was escalated to, else the tier of its queue; at none, it escalates to the second tier."
	>
		{#snippet actions()}
			<Button onclick={startCreate}><Plus size={16} /> New Tier</Button>
		{/snippet}
		{#if groups.length === 0}
			<p class="text-sm text-fg-muted">No tiers yet.</p>
		{/if}
		{#each groups as group (group.orgId)}
			{#if data.providers.length > 1 || groups.length > 1}
				<h3 class="mt-2 mb-1 text-sm font-semibold text-fg">{orgName(group.orgId)}</h3>
			{/if}
			<ol class="flex flex-col divide-y divide-border" aria-label="Tiers of {orgName(group.orgId)}">
				{#each group.tiers as tier, i (tier.id)}
					<li class="flex flex-wrap items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="text-sm font-medium text-fg">
								<span class="mr-1 font-mono text-fg-muted">{i + 1}.</span>
								{tier.name}
							</p>
							<p class="mt-0.5 text-sm text-fg-muted">
								{tier.queueName ? `Queue ${tier.queueName}` : 'Keeps the ticket’s queue'} ·
								{tier.teamName ? `Team ${tier.teamName}` : 'No team'}
							</p>
							{#if tier.description}
								<p class="mt-0.5 text-sm text-fg-muted">{tier.description}</p>
							{/if}
						</div>
						<div class="flex items-center gap-2">
							{#each [{ by: -1, label: 'Move Up', show: i > 0 }, { by: 1, label: 'Move Down', show: i < group.tiers.length - 1 }] as move (move.by)}
								{#if move.show}
									<form method="POST" action="?/reorder" use:enhance={done('Tier moved.')}>
										<input type="hidden" name="orgId" value={group.orgId} />
										{#each moved(group.tiers, i, move.by) as id (id)}
											<input type="hidden" name="ids" value={id} />
										{/each}
										<Button
											size="sm"
											type="submit"
											variant="ghost"
											aria-label="{move.label}: {tier.name}"
											title={move.label}
										>
											{#if move.by < 0}<ArrowUp size={15} />{:else}<ArrowDown size={15} />{/if}
										</Button>
									</form>
								{/if}
							{/each}
							<Button size="sm" onclick={() => edit(tier)}>Edit</Button>
							<form method="POST" action="?/delete" use:enhance={done('Tier deleted.')}>
								<input type="hidden" name="id" value={tier.id} />
								<Button size="sm" type="submit" variant="ghost">Delete</Button>
							</form>
						</div>
					</li>
				{/each}
			</ol>
		{/each}
	</Card>
</div>

<Dialog bind:open={creating} title="New Tier" description="It's added above the others.">
	<form method="POST" action="?/create" class="flex flex-col gap-4" use:enhance={created}>
		{#if createError}
			<p role="alert" class="text-sm text-danger">{createError}</p>
		{/if}
		{#if data.providers.length > 1}
			<Field label="Belongs to" for="tier-org">
				<Select id="tier-org" name="orgId" bind:value={owner} options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={owner} />
		{/if}
		{@render fields('tier', owner, null)}
		<div class="flex justify-end gap-2">
			<Button onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Add Tier</Button>
		</div>
	</form>
</Dialog>

<Dialog bind:open title="Edit Tier">
	{#if editing}
		<form
			method="POST"
			action="?/update"
			class="flex flex-col gap-4"
			use:enhance={done('Tier saved.', () => (open = false))}
		>
			<input type="hidden" name="id" value={editing.id} />
			<input type="hidden" name="version" value={editing.version} />
			{@render fields('edit', editing.orgId, editing)}
			<div class="flex justify-end gap-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</form>
	{/if}
</Dialog>
