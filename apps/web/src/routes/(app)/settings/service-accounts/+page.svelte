<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let creating = $state(false);
	let createError = $state('');
	function startCreate() {
		createError = '';
		creating = true;
	}

	/** Creating opens the new account, where its tokens are made; errors stay in the dialog. */
	const created: SubmitFunction =
		() =>
		async ({ result, update }) => {
			if (result.type === 'redirect') {
				toast.push({ title: 'Service account created.', tone: 'success' });
				creating = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				createError = failed?.message ?? 'Something went wrong.';
			}
			await update({ reset: false });
		};
</script>

<PageTitle title="Service Accounts · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Service Accounts"
		description="Identities for integrations and scripts. They hold roles like people but sign in only with API tokens."
	>
		{#snippet actions()}
			<Button onclick={startCreate}><Plus size={16} /> New Service Account</Button>
		{/snippet}
		{#if data.accounts.length === 0}
			<p class="text-sm text-fg-muted">No service accounts yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.accounts as account (account.id)}
					<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<a
								href={resolve('/(app)/settings/service-accounts/[id]', { id: account.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{account.displayName}
							</a>
							{#if account.description}
								<p class="mt-0.5 text-sm text-fg-muted">{account.description}</p>
							{/if}
						</div>
						<Badge tone={account.status === 'active' ? 'success' : 'neutral'}>
							{account.status}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog bind:open={creating} title="New Service Account">
	<form method="POST" action="?/create" class="flex flex-col gap-4" use:enhance={created}>
		{#if createError}
			<p role="alert" class="text-sm text-danger">{createError}</p>
		{/if}
		<Field label="Name" for="saName">
			<Input id="saName" name="name" required maxlength={200} placeholder="e.g. RMM sync" />
		</Field>
		<Field label="Description" for="saDescription">
			<Input id="saDescription" name="description" maxlength={500} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create Service Account</Button>
		</div>
	</form>
</Dialog>
