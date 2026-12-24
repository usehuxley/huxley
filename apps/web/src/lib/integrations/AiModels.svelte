<!--
	An AI provider's models (ADR-140): those the vendor listed last, and
	those its document offers. Refresh Models asks the vendor again.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type Model = components['schemas']['AiModel'];

	let {
		orgId,
		integration,
		list
	}: {
		orgId: string;
		integration: string;
		list: { models: Model[]; fetchedAt: string | null; error: string | null } | null;
	} = $props();
	let refreshing = $state(false);
</script>

<Card
	title="Models"
	description="The models AI steps and Settings → AI can choose from this provider. You can also type any model the vendor offers."
>
	<form
		method="POST"
		action="?/refreshModels"
		class="mb-3 flex flex-wrap items-center gap-3"
		use:enhance={() => {
			refreshing = true;
			return async ({ update }) => {
				await update({ reset: false });
				refreshing = false;
			};
		}}
	>
		<input type="hidden" name="orgId" value={orgId} />
		<input type="hidden" name="integration" value={integration} />
		<Button type="submit" variant="secondary" size="sm" disabled={refreshing}>
			{refreshing ? 'Asking…' : 'Refresh Models'}
		</Button>
		<span class="text-xs text-fg-muted">
			{list?.fetchedAt
				? `Listed ${new Date(list.fetchedAt).toLocaleString()}`
				: 'Not listed from the vendor yet.'}
		</span>
	</form>
	{#if list?.error}
		<p class="mb-2 text-sm text-danger" role="status">{list.error}</p>
	{/if}
	{#if list && list.models.length}
		<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Models">
			{#each list.models as model (`${model.use}:${model.id}`)}
				<li class="flex flex-wrap items-center gap-2 py-1.5">
					<span class="font-mono text-xs">{model.id}</span>
					{#if model.label && model.label !== model.id}
						<span class="text-fg-muted">{model.label}</span>
					{/if}
					<Badge tone={model.use === 'embeddings' ? 'info' : 'neutral'}>
						{model.use === 'embeddings' ? 'Embeddings' : 'Chat'}
					</Badge>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="text-sm text-fg-muted">None listed yet.</p>
	{/if}
</Card>
