<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, Input, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let canManage = $derived(data.user.grantedPermissions.includes('team:manage'));

	let creating = $state(false);
	let createError = $state('');
	function startCreate() {
		createError = '';
		creating = true;
	}

	/** Creating opens the new team; errors stay in the dialog. */
	const created: SubmitFunction =
		() =>
		async ({ result, update }) => {
			if (result.type === 'redirect') {
				toast.push({ title: 'Team created.', tone: 'success' });
				creating = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				createError = failed?.message ?? 'Something went wrong.';
			}
			await update({ reset: false });
		};
</script>

<PageTitle title="Teams · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Teams"
		description="Groups of people who share roles. Members get a team's roles on top of their own."
	>
		{#snippet actions()}
			{#if canManage}
				<Button onclick={startCreate}><Plus size={16} /> New Team</Button>
			{/if}
		{/snippet}
		{#if data.teams.length === 0}
			<p class="text-sm text-fg-muted">No teams yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.teams as team (team.id)}
					<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<a
								href={resolve('/(app)/settings/teams/[id]', { id: team.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{team.name}
							</a>
							{#if team.description}<p class="mt-0.5 text-sm text-fg-muted">
									{team.description}
								</p>{/if}
						</div>
						<span class="text-sm text-fg-muted">
							{team.memberCount} member{team.memberCount === 1 ? '' : 's'}
						</span>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog bind:open={creating} title="New Team">
	<form method="POST" action="?/create" class="flex flex-col gap-4" use:enhance={created}>
		{#if createError}
			<p role="alert" class="text-sm text-danger">{createError}</p>
		{/if}
		<Field label="Name" for="teamName">
			<Input id="teamName" name="name" required maxlength={100} placeholder="e.g. Service desk" />
		</Field>
		<Field label="Description" for="teamDescription">
			<Input id="teamDescription" name="description" maxlength={500} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create Team</Button>
		</div>
	</form>
</Dialog>
