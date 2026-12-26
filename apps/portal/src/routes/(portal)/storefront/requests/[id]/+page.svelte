<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Card } from '@usehuxley/ui';
	import { BILLING, STATUS } from '#lib/quotes/format.ts';
	import { REQUEST_STATUS, price } from '#lib/storefront/format.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.request);
	let status = $derived(REQUEST_STATUS[r.status] ?? REQUEST_STATUS.requested);
</script>

<svelte:head>
	<title>Request {r.number} · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-3xl flex-col gap-6">
	<div>
		<a href={resolve('/(portal)/storefront/requests')} class="text-sm text-fg-muted hover:text-fg">
			← Your Requests
		</a>
		<div class="mt-2 flex flex-wrap items-center gap-3">
			<h1 class="text-2xl font-semibold text-fg">Request {r.number}</h1>
			<Badge tone={status.tone}>{status.label}</Badge>
		</div>
		<p class="mt-1 text-fg-muted">
			Sent by {r.requesterName} on {new Date(r.createdAt).toLocaleDateString()}.
		</p>
	</div>
	{#if data.sent}
		<p
			class="rounded-md border border-success/40 bg-success/10 px-3 py-2 text-sm text-fg"
			role="status"
		>
			Thanks — your request is with us. We’ll send you a quote.
		</p>
	{/if}

	<Card title="What You Asked For">
		<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Requested items">
			{#each r.lines as l (l.id)}
				{@const estimate = price(
					{
						price: l.price,
						priceMax: l.priceMax,
						currency: l.currency ?? r.currency,
						billing: l.billing
					},
					BILLING
				)}
				<li class="flex flex-wrap items-start justify-between gap-2 py-2 first:pt-0">
					<div>
						<p class="font-medium text-fg">{l.quantity} × {l.name}</p>
						{#if l.note}<p class="text-fg-muted">{l.note}</p>{/if}
					</div>
					<span class="text-fg-muted">
						{estimate ? `about ${estimate} / ${l.unit}` : 'Price on request'}
					</span>
				</li>
			{/each}
			{#if r.customRequest}
				<li class="py-2">
					<p class="font-medium text-fg">Not listed</p>
					<p class="whitespace-pre-line text-fg-muted">{r.customRequest}</p>
				</li>
			{/if}
		</ul>
		{#if r.note}
			<p class="mt-3 rounded-md bg-surface-sunken px-3 py-2 text-sm whitespace-pre-line text-fg">
				{r.note}
			</p>
		{/if}
	</Card>

	<Card title="Quotes">
		{#if r.quotes.length === 0}
			<p class="text-sm text-fg-muted">
				{r.status === 'closed'
					? 'This request is closed.'
					: 'We’re working on it. Quotes we send for it show up here.'}
			</p>
		{:else}
			<ul class="flex flex-col gap-2 text-sm" aria-label="Quotes for this request">
				{#each r.quotes as q (q.id)}
					{@const qs = STATUS[q.status] ?? STATUS.sent}
					<li class="flex items-center justify-between gap-2">
						<a
							href={resolve('/(portal)/quotes/[id]', { id: q.id })}
							class="font-medium text-accent hover:underline"
						>
							Q-{q.number} · {q.title}
						</a>
						<Badge tone={qs.tone}>{qs.label}</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
