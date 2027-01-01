<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Search } from '@lucide/svelte';
	import { Badge, Button, EmptyState, Input, Select, Table, Th, TableView } from '@usehuxley/ui';
	import { INVOICE_STATUSES, invRef, invoiceTone, money } from '#lib/billing/labels.ts';
	import { REVIEW_STATUSES, label as labelOf, reviewTone } from '#lib/sales/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	const label = (s: string) => INVOICE_STATUSES.find((x) => x.value === s)?.label ?? s;

	const view = new TableView(() => data.invoices, {
		invoice: (i) => i.number,
		client: (i) => i.orgName,
		status: (i) => label(i.status),
		period: (i) => i.periodStart,
		total: (i) => Number(i.total)
	});
</script>

<PageTitle title="Invoices · Billing" />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/billing')} class="text-sm text-fg-muted hover:text-fg">← Billing</a>
		<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">Invoices</h1>
		{#if data.runId}<p class="mt-1 text-sm text-fg-subtle">From one billing run.</p>{/if}
	</div>

	{#if data.runId && data.canApprove && data.invoices.some((i) => i.status === 'draft')}
		<form method="POST" action="?/approveRun" use:enhance class="flex flex-wrap items-center gap-3">
			<input type="hidden" name="runId" value={data.runId} />
			<Button type="submit" variant="primary">Approve the Run</Button>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" name="submitReviews" checked /> Submit those that need review
			</label>
		</form>
	{/if}
	{#if form && 'approval' in form && form.approval}
		<section
			class="rounded-card border border-border bg-surface p-4 text-sm"
			aria-label="Run approval"
		>
			<p class="font-semibold text-fg">
				{form.approval.approved.length} approved{form.approval.exceptions.length
					? `, ${form.approval.exceptions.length} left out`
					: ''}.
			</p>
			{#if form.approval.exceptions.length}
				<ul class="mt-2 flex flex-col gap-1">
					{#each form.approval.exceptions as x (x.invoiceId)}
						<li>
							<a
								href={resolve('/(app)/billing/invoices/[id]', { id: x.invoiceId })}
								class="font-semibold text-accent hover:underline"
							>
								{invRef(x.number)}
							</a>
							{x.orgName}: {x.reason}
						</li>
					{/each}
				</ul>
			{/if}
		</section>
	{/if}
	{#if form && 'message' in form && form.message}
		<p class="text-sm text-danger" role="alert">{form.message}</p>
	{/if}

	<form method="GET" class="flex flex-wrap items-center gap-2" role="search">
		{#if data.runId}<input type="hidden" name="runId" value={data.runId} />{/if}
		<label for="status" class="sr-only">Status</label>
		<Select
			id="status"
			name="status"
			value={data.status}
			options={[{ value: '', label: 'Any status' }, ...INVOICE_STATUSES.map((s) => ({ ...s }))]}
		/>
		<label for="q" class="sr-only">Search invoices</label>
		<Input id="q" name="q" value={data.q} placeholder="INV number or client" class="w-56" />
		<Button type="submit"><Search size={16} /> Search</Button>
	</form>

	{#if data.invoices.length === 0}
		<EmptyState
			title="No invoices"
			description="Run billing to draft invoices from billable work."
		/>
	{:else}
		<Table {view} noun="invoices" aria-label="Invoices">
			<thead>
				<tr>
					<Th sort="invoice">Invoice</Th>
					<Th sort="client">Client</Th>
					<Th sort="status">Status</Th>
					<Th sort="period">Period</Th>
					<Th sort="total" align="right">Total</Th>
				</tr>
			</thead>
			<tbody>
				{#each view.shown as i (i.id)}
					<tr>
						<td>
							<a data-row-link href={resolve('/(app)/billing/invoices/[id]', { id: i.id })}>
								{invRef(i.number)}
							</a>
							{#if i.kind === 'credit_memo'}<Badge>Credit memo</Badge>{/if}
						</td>
						<td class="text-fg-muted">{i.orgName}</td>
						<td>
							<Badge tone={invoiceTone(i.status)}>{label(i.status)}</Badge>
							{#if i.onHold}<Badge tone="warning">On hold</Badge>{/if}
							{#if i.status === 'draft' && i.reviewStatus !== 'not_needed'}
								<Badge tone={reviewTone(i.reviewStatus)}>
									{labelOf(REVIEW_STATUSES, i.reviewStatus)}
								</Badge>
							{/if}
						</td>
						<td class="text-fg-muted">
							{i.periodStart ?? ''}{i.periodEnd ? ` to ${i.periodEnd}` : ''}
						</td>
						<td class="text-right font-mono tabular-nums">
							{money(i.total, i.currency)}
						</td>
					</tr>
				{/each}
			</tbody>
		</Table>
	{/if}
</div>
