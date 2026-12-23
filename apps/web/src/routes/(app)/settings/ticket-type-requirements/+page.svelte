<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { Button, Card } from '@usehuxley/ui';
	import RequirementsDialog from '#lib/workforce/RequirementsDialog.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let requiring = $state(false);
	let requiringType: { id: string; name: string } | null = $state(null);
	const summary = (id: string) =>
		(data.requirements[id] ?? [])
			.map((r) => (r.certificationId ? r.name : `${r.name} (level ${r.minLevel})`))
			.join(', ');
</script>

<PageTitle title="Ticket Type Requirements · Settings" />

<Card
	title="Ticket Type Requirements"
	description="Skills and certifications a kind of ticket needs, on top of its queue's (set under Service Queues). Weighed when recommending and assigning people."
>
	{#if data.ticketTypes.length === 0}
		<p class="text-sm text-fg-muted">No ticket types.</p>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Ticket types">
			{#each data.ticketTypes as t (t.id)}
				<li class="flex items-center justify-between gap-3 py-2">
					<div class="min-w-0">
						<p class="text-sm text-fg">{t.name}</p>
						<p class="text-xs text-fg-muted">
							{summary(t.id) ? `Requires ${summary(t.id)}` : 'No requirements'}
						</p>
					</div>
					<Button
						size="sm"
						aria-label="Requirements for {t.name}"
						onclick={() => {
							requiringType = t;
							requiring = true;
						}}
					>
						Requirements
					</Button>
				</li>
			{/each}
		</ul>
	{/if}
</Card>

{#if requiringType}
	<RequirementsDialog
		bind:open={requiring}
		title="What {requiringType.name} Tickets Require"
		targetId={requiringType.id}
		current={data.requirements[requiringType.id] ?? []}
		skills={data.skills}
		certifications={data.certifications}
	/>
{/if}
