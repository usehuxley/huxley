<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import {
		CONSENT,
		CONSENT_SOURCES,
		MEMBER_STATUSES,
		SUPPRESSIONS,
		campaignRef,
		label,
		memberTone
	} from './labels.ts';

	type Marketing = {
		consent: {
			status?: string | null;
			source?: string | null;
			note?: string | null;
			changedByName?: string | null;
			changedAt?: string | null;
			suppressed?: string | null;
		};
		history: { status?: string | null; source: string; changedAt: string }[];
		campaigns: { campaignId: string; number: number; name: string; status: string }[];
		canManage: boolean;
	};
	/** A contact's marketing consent and campaigns (ADR-146). */
	let { marketing }: { marketing: Marketing } = $props();
	let consent = $derived(marketing.consent);

	const saved: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') toast.push({ title: 'Consent recorded.', tone: 'success' });
			else if (result.type === 'failure') {
				const data = result.data as { consent?: { message?: string } } | undefined;
				toast.push({ title: data?.consent?.message ?? 'Could not record it.', tone: 'danger' });
			}
		};
	const when = (iso: string) => new Date(iso).toLocaleDateString();
</script>

<Card
	title="Marketing"
	description="Whether they get campaign email, and the campaigns they’re in."
>
	<div class="flex flex-col gap-4">
		<div class="flex flex-wrap items-center gap-2 text-sm">
			<Badge
				tone={consent.status === 'opted_in'
					? 'success'
					: consent.status === 'opted_out'
						? 'danger'
						: 'neutral'}
			>
				{consent.status ? label(CONSENT, consent.status) : 'Consent not recorded'}
			</Badge>
			{#if consent.suppressed}
				<Badge tone="danger">Address {label(SUPPRESSIONS, consent.suppressed).toLowerCase()}</Badge>
			{/if}
			{#if consent.changedAt}
				<span class="text-fg-muted">
					{label(CONSENT_SOURCES, consent.source ?? '')}, {when(
						consent.changedAt
					)}{#if consent.changedByName}
						by {consent.changedByName}{/if}
				</span>
			{/if}
		</div>
		{#if consent.note}<p class="text-sm text-fg-muted">{consent.note}</p>{/if}

		{#if marketing.canManage}
			<form
				method="POST"
				action="?/consent"
				class="grid items-end gap-3 sm:grid-cols-[12rem_10rem_1fr_auto]"
				use:enhance={saved}
			>
				<Field label="Consent" for="consentStatus">
					<Select
						id="consentStatus"
						name="status"
						value={consent.status ?? ''}
						options={[{ value: '', label: 'Not recorded' }, ...CONSENT]}
					/>
				</Field>
				<Field label="How" for="consentSource">
					<Select
						id="consentSource"
						name="source"
						value="manual"
						options={CONSENT_SOURCES.filter((s) => ['manual', 'import', 'form'].includes(s.value))}
					/>
				</Field>
				<Field label="Note" for="consentNote">
					<Input
						id="consentNote"
						name="note"
						maxlength={500}
						value={consent.note ?? ''}
						placeholder="e.g. Asked at the QBR"
					/>
				</Field>
				<Button type="submit">Record</Button>
			</form>
		{/if}

		{#if marketing.history.length > 1}
			<details class="text-sm">
				<summary class="cursor-pointer text-fg-muted">Consent history</summary>
				<ul class="mt-2 flex flex-col gap-1" aria-label="Consent history">
					{#each marketing.history as h, i (i)}
						<li class="text-fg-muted">
							{when(h.changedAt)}: {h.status ? label(CONSENT, h.status) : 'Not recorded'}
							({label(CONSENT_SOURCES, h.source)})
						</li>
					{/each}
				</ul>
			</details>
		{/if}

		{#if marketing.campaigns.length > 0}
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Campaigns">
				{#each marketing.campaigns as c (c.campaignId)}
					<li class="flex items-center justify-between gap-3 py-2">
						<a
							href={resolve('/(app)/marketing/campaigns/[id]', { id: c.campaignId })}
							class="font-medium text-fg hover:text-accent"
						>
							<span class="font-mono text-xs text-fg-subtle">{campaignRef(c.number)}</span>
							{c.name}
						</a>
						<Badge tone={memberTone(c.status)}>{label(MEMBER_STATUSES, c.status)}</Badge>
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-fg-muted">Not in any campaigns.</p>
		{/if}
	</div>
</Card>
