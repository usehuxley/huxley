<script lang="ts">
	import { enhance } from '$app/forms';
	import { FilePenLine, Plus } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import AgreementDialog from './AgreementDialog.svelte';
	import { AGREEMENT_STATUSES, hours, kindLabel, OUTCOME, type AgreementKind } from './coverage.ts';

	type Agreement = components['schemas']['Agreement'];
	type Usage = components['schemas']['AgreementUsage'];
	type WorkType = components['schemas']['WorkType'];
	type AssetType = components['schemas']['AssetType'];
	type Product = components['schemas']['CatalogProduct'];

	type Props = {
		agreements: Agreement[];
		usage: Record<string, Usage | null>;
		workTypes: WorkType[];
		assetTypes: AssetType[];
		products: Product[];
		slaPolicies: { id: string; name: string }[];
		canManage: boolean;
		/** Can send documents for signature here. */
		canSign?: boolean;
		errors: Record<string, string>;
		/** On a provider's page: its own agreements, which reach its clients too. */
		provider?: boolean;
	};
	let {
		agreements,
		usage,
		workTypes,
		assetTypes,
		products,
		slaPolicies,
		canManage,
		canSign = false,
		errors,
		provider = false
	}: Props = $props();

	let dialog: { start: (a: Agreement | null) => void } | undefined = $state();
	let workTypeName = $derived(new Map(workTypes.map((w) => [w.id, w.name])));
	let assetTypeName = $derived(new Map(assetTypes.map((t) => [t.id, t.name])));
	const covers = (k: AgreementKind) => k === 'managed' || k === 'block_hours';

	function coverage(a: Agreement): string {
		if (!covers(a.kind)) return 'All billable work at the agreed rates';
		const what = a.coversAllWorkTypes
			? 'All work'
			: a.workTypeIds.map((w) => workTypeName.get(w) ?? 'Unknown').join(', ');
		const assets =
			a.assetTypeIds.length > 0
				? ` on ${a.assetTypeIds.map((t) => assetTypeName.get(t) ?? 'Unknown').join(', ')}`
				: '';
		const allowance =
			a.kind === 'block_hours' && a.blockMinutes
				? `, a block of ${hours(a.blockMinutes)}`
				: a.monthlyMinutes
					? `, up to ${hours(a.monthlyMinutes)} a month`
					: '';
		return `${what}${assets}${allowance}`;
	}
</script>

<Card
	title="Agreements"
	description={provider
		? "This provider's own agreements. They apply to its clients too, after a client's own agreements, and show how this month's time falls under them."
		: "What this client has agreed to, what it covers, and how this month's time falls under it."}
>
	{#snippet actions()}
		{#if canManage}
			<Button size="sm" onclick={() => dialog?.start(null)}>
				<Plus size={14} /> New Agreement
			</Button>
		{/if}
	{/snippet}
	{#if agreements.length === 0}
		<EmptyState
			title="No Agreements"
			description={provider
				? 'None at this provider. Its clients’ own agreements still apply to them.'
				: "Time on this client's tickets is billable."}
		/>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Agreements">
			{#each agreements as a (a.id)}
				{@const used = usage[a.id]}
				<li class="flex flex-col gap-2 py-3 first:pt-0">
					<div class="flex flex-wrap items-center justify-between gap-2">
						<div class="flex flex-wrap items-center gap-2">
							{#if canManage}
								<button
									type="button"
									class="font-medium text-fg hover:underline"
									onclick={() => dialog?.start(a)}
								>
									{a.name}
								</button>
							{:else}
								<span class="font-medium text-fg">{a.name}</span>
							{/if}
							<Badge>{kindLabel(a.kind)}</Badge>
							<Badge
								tone={a.status === 'active'
									? 'success'
									: a.status === 'cancelled'
										? 'neutral'
										: 'warning'}
							>
								{AGREEMENT_STATUSES.find((s) => s.value === a.status)?.label}
							</Badge>
						</div>
						<div class="flex items-center gap-2">
							<span class="text-xs text-fg-muted">
								{a.startsOn} – {a.endsOn ?? 'ongoing'}{a.autoRenew ? ' · renews' : ''}
							</span>
							{#if canSign && a.status !== 'cancelled'}
								<form method="POST" action="?tab=agreements&/agreementSign" use:enhance>
									<input type="hidden" name="agreementId" value={a.id} />
									<Button size="sm" variant="ghost" type="submit">
										<FilePenLine size={14} /> Send for Signature
									</Button>
								</form>
							{/if}
						</div>
					</div>
					<p class="text-sm text-fg-muted">{coverage(a)}</p>
					{#if a.slaPolicyName}
						<p class="text-xs text-fg-muted">SLA: {a.slaPolicyName}</p>
					{/if}
					{#if a.rates.length > 0}
						<p class="text-xs text-fg-muted">
							Rates: {a.rates
								.map((r) => `${r.workTypeName ?? 'Default'} ${r.hourlyRate} ${a.currency}/h`)
								.join(' · ')}
						</p>
					{/if}
					{#if a.lines.length > 0}
						<ul class="text-xs text-fg-muted" aria-label="Lines of {a.name}">
							{#each a.lines as l (l.id)}
								<li>
									{l.quantity} × {l.description}{l.effectivePrice
										? ` at ${l.effectivePrice} ${a.currency}`
										: ''}, {l.billing}
								</li>
							{/each}
						</ul>
					{/if}
					{#if used}
						<div class="text-sm" data-testid="agreement-usage">
							<p class="text-fg">
								This month: {hours(used.coveredMinutes)} covered, {hours(used.billableMinutes)} billable{used.amount
									? ` (${used.amount} ${used.currency})`
									: ''}
							</p>
							{#if used.entries.length > 0}
								<ul class="mt-1 text-xs text-fg-muted">
									{#each used.entries as e (e.timeEntryId)}
										<li class="flex flex-wrap items-center gap-1">
											<Badge tone={OUTCOME[e.outcome].tone}>{OUTCOME[e.outcome].label}</Badge>
											{e.workedOn} · {e.ticketReference ?? ''} · {e.workTypeName} · {hours(
												e.minutes
											)}
											{#if e.billableMinutes > 0}· {hours(e.billableMinutes)} billable{/if}
										</li>
									{/each}
								</ul>
							{/if}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</Card>

<AgreementDialog
	bind:this={dialog}
	{workTypes}
	{assetTypes}
	{products}
	{slaPolicies}
	{errors}
	action="?tab=agreements&/agreementSave"
	deleteAction="?tab=agreements&/agreementDelete"
/>
