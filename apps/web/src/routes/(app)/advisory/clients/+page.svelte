<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import { scoreTone } from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Advised clients · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Advised clients</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			Each client's tier, advisors, and how well it lines up with your standards.
		</p>
	</div>

	<form method="GET" class="flex items-center gap-2">
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="mine" checked={data.mine} /> Only clients I advise
		</label>
		<Button type="submit">Show</Button>
	</form>

	<Card>
		{#if data.clients.length === 0}
			<EmptyState
				title="No clients"
				description={data.mine
					? "You're not the vCIO, vCISO or account manager for any client yet."
					: 'No active client companies here.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Clients">
				{#each data.clients as c (c.orgId)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/advisory/clients/[id]', { id: c.orgId })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{c.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{c.tierName ?? 'No tier'}{#if c.vcioNames.length > 0}
									· vCIO {c.vcioNames.join(', ')}{/if}{#if c.vcisoNames.length > 0}
									· vCISO {c.vcisoNames.join(', ')}{/if}
							</p>
						</div>
						{#if c.openReviews}<Badge tone="info">Review open</Badge>{/if}
						{#if c.misaligned}<Badge tone="danger">{c.misaligned} misaligned</Badge>{/if}
						{#if c.due}<Badge tone="warning">{c.due} due</Badge>{/if}
						<Badge tone={scoreTone(c.alignment)}>
							{c.alignment == null ? 'Not scored' : `${Math.round(c.alignment)}% aligned`}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
