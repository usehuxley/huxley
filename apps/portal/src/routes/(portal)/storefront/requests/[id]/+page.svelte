<script lang="ts">
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input } from '@usehuxley/ui';
	import { BILLING, STATUS } from '#lib/quotes/format.ts';
	import { REQUEST_STATUS, price } from '#lib/storefront/format.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let r = $derived(data.request);
	let status = $derived(REQUEST_STATUS[r.status] ?? REQUEST_STATUS.requested);
	let editing = $state(false);
	let confirmCancel = $state(false);
	// Lines whose item has left the storefront can't be kept when changing.
	let kept = $derived(r.lines.filter((l) => l.itemId));
	const when = (iso: string) => new Date(iso).toLocaleDateString();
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
			{r.status === 'pending_approval'
				? 'Thanks — your request is waiting for an approver at your company. Once they approve it, it comes to us for a quote.'
				: 'Thanks — your request is with us. We’ll send you a quote.'}
		</p>
	{/if}
	{#if form?.message}
		<p class="text-sm text-danger" role="alert">{form.message}</p>
	{/if}

	{#if r.status === 'pending_approval'}
		<Card title="Approval">
			{#if form && 'decided' in form}
				<p class="text-sm text-fg" role="status">
					Thanks — your decision is recorded. The request updates in a moment.
				</p>
			{:else if r.canDecide}
				<form method="POST" action="?/decide" use:enhance class="flex flex-col gap-3">
					<p class="text-sm text-fg">
						{r.requesterName} asked for this. Approve it to send it to us for a quote.
					</p>
					<Field label="Note (optional)" for="decision-note">
						<textarea
							id="decision-note"
							name="note"
							rows="2"
							maxlength="2000"
							class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
						></textarea>
					</Field>
					<div class="flex gap-2">
						<Button type="submit" variant="primary" name="decision" value="approve">Approve</Button>
						<Button type="submit" variant="danger" name="decision" value="reject">Reject</Button>
					</div>
				</form>
			{:else}
				<p class="text-sm text-fg-muted">
					Waiting for an approver at your company. It comes to us once they approve it.
				</p>
			{/if}
		</Card>
	{:else if r.approvalStatus === 'approved' || r.approvalStatus === 'rejected'}
		<p class="text-sm text-fg-muted">
			{r.approvalStatus === 'approved' ? 'Approved' : 'Not approved'}
			{r.decidedByName ? `by ${r.decidedByName}` : 'automatically'}{r.decidedAt
				? ` on ${when(r.decidedAt)}`
				: ''}.{#if r.decisionNote}
				“{r.decisionNote}”{/if}
		</p>
	{/if}
	{#if r.status === 'cancelled'}
		<p class="text-sm text-fg-muted">
			Cancelled by {r.cancelledByName ?? 'your company'}{r.cancelledAt
				? ` on ${when(r.cancelledAt)}`
				: ''}.
		</p>
	{/if}

	{#if editing && r.canEdit}
		<Card title="Change Your Request">
			<form
				method="POST"
				action="?/edit"
				use:enhance={() =>
					async ({ result, update }) => {
						await update();
						if (result.type === 'success') editing = false;
					}}
				class="flex flex-col gap-4"
			>
				<input type="hidden" name="version" value={r.version} />
				{#each kept as l (l.id)}
					<fieldset class="grid gap-2 sm:grid-cols-[1fr_7rem]">
						<legend class="mb-1 text-sm font-medium text-fg">{l.name}</legend>
						<input type="hidden" name="itemId" value={l.itemId} />
						<Field label="Note" for="note-{l.id}">
							<Input id="note-{l.id}" name="lineNote" value={l.note} maxlength={1000} />
						</Field>
						<Field label="Quantity" for="qty-{l.id}" hint="0 removes it">
							<Input
								id="qty-{l.id}"
								name="quantity"
								type="number"
								min="0"
								step="any"
								value={l.quantity}
							/>
						</Field>
					</fieldset>
				{/each}
				{#if kept.length < r.lines.length}
					<p class="text-sm text-fg-muted">
						Items no longer in the storefront are left out when you save.
					</p>
				{/if}
				<Field label="Anything not listed" for="edit-custom">
					<textarea
						id="edit-custom"
						name="customRequest"
						rows="2"
						maxlength="4000"
						class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
						>{r.customRequest}</textarea
					>
				</Field>
				<Field label="Note" for="edit-note">
					<textarea
						id="edit-note"
						name="note"
						rows="2"
						maxlength="4000"
						class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
						>{r.note}</textarea
					>
				</Field>
				<div class="flex gap-2">
					<Button type="submit" variant="primary">Save Changes</Button>
					<Button type="button" onclick={() => (editing = false)}>Discard</Button>
				</div>
			</form>
		</Card>
	{/if}

	<Card title="What You Asked For">
		{#if r.canEdit && !editing}
			<div class="mb-3 flex flex-wrap items-center gap-2">
				<Button size="sm" onclick={() => (editing = true)}>Change Request</Button>
				{#if confirmCancel}
					<form method="POST" action="?/cancel" use:enhance class="flex items-center gap-2">
						<span class="text-sm text-fg">Cancel this request?</span>
						<Button type="submit" size="sm" variant="danger">Yes, Cancel It</Button>
						<Button type="button" size="sm" onclick={() => (confirmCancel = false)}>Keep It</Button>
					</form>
				{:else}
					<Button size="sm" variant="ghost" onclick={() => (confirmCancel = true)}>
						Cancel Request
					</Button>
				{/if}
			</div>
		{/if}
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
				{r.status === 'closed' || r.status === 'cancelled' || r.status === 'rejected'
					? 'This request is closed.'
					: r.status === 'pending_approval'
						? 'Quotes show up here once it’s approved and we’ve quoted it.'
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
