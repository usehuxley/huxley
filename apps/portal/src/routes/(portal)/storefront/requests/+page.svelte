<script lang="ts">
	import { resolve } from '$app/paths';
	import { ShoppingBag } from '@lucide/svelte';
	import { Badge, Card, EmptyState } from '@usehuxley/ui';
	import { REQUEST_STATUS } from '#lib/storefront/format.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const when = (iso: string) => new Date(iso).toLocaleDateString();
	const summary = (r: (typeof data.requests)[number]) => {
		const names = r.lines.map((l) => `${l.quantity} × ${l.name}`);
		if (r.customRequest) names.push(r.customRequest);
		return names.join(', ');
	};
</script>

<svelte:head>
	<title>Your Requests · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div>
		<a href={resolve('/(portal)/storefront')} class="text-sm text-fg-muted hover:text-fg">
			← Storefront
		</a>
		<h1 class="mt-2 text-2xl font-semibold text-fg">Your Requests</h1>
		<p class="mt-1 text-fg-muted">What you’ve asked us to quote, and where each one is.</p>
	</div>
	<Card>
		{#if data.requests.length === 0}
			<EmptyState
				title="No requests yet"
				description="Choose items in the storefront and request a quote."
			>
				{#snippet icon()}<ShoppingBag size={24} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Requests">
				{#each data.requests as r (r.id)}
					{@const status = REQUEST_STATUS[r.status] ?? REQUEST_STATUS.requested}
					<li class="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0">
						<div class="min-w-0">
							<a
								href={resolve('/(portal)/storefront/requests/[id]', { id: r.id })}
								class="font-medium text-fg hover:underline"
							>
								Request {r.number}
							</a>
							<p class="truncate text-xs text-fg-muted">
								{when(r.createdAt)} · {r.requesterName} · {summary(r)}
							</p>
						</div>
						<Badge tone={status.tone}>{status.label}</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
