<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import { picklistOptions } from '#lib/picklists/options.ts';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { RISK_STATUSES, TREATMENTS } from '#lib/compliance/risk.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.risk);
	let treatment = $derived(data.risk.treatment ?? '');
	let removing = $state(false);
	type Tone = 'success' | 'warning' | 'danger' | 'info' | 'neutral';
	const tone = (t: string | null | undefined): Tone =>
		t === 'success' || t === 'warning' || t === 'danger' || t === 'info' ? t : 'neutral';
	const levels = (list: { value: number; label: string }[] | undefined) =>
		(list ?? []).map((l) => ({ value: String(l.value), label: `${l.value} · ${l.label}` }));
	// A year from today, as YYYY-MM-DD.
	const inAYear = () => new Date(Date.now() + 365 * 86_400_000).toISOString().slice(0, 10);
	let open = $derived(data.acceptances.find((a) => a.status === 'requested'));
	const STATUS: Record<string, string> = {
		requested: 'Waiting on the client',
		accepted: 'Accepted',
		declined: 'Declined',
		withdrawn: 'Withdrawn',
		expired: 'Lapsed'
	};
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<PageTitle title={`${r.title} · Risks`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<a href={resolve('/(app)/compliance/risks')} class="text-sm text-fg-muted hover:text-fg">
				Risks
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{r.title}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>
					{r.orgName}{#if r.programName}
						· {r.programName}{/if}
				</span>
				{#if r.source === 'access_map' && r.sourceRef}
					<a
						href={resolve('/(app)/compliance/access-map/[id]', { id: r.sourceRef })}
						class="hover:text-fg hover:underline"
					>
						From the Access Map
					</a>
				{/if}
				<Badge tone={tone(r.inherent.tone)}>
					Inherent {r.inherent.band ?? ''} · {r.inherent.value}
				</Badge>
				{#if r.residual}
					<Badge tone={tone(r.residual.tone)}>
						Residual {r.residual.band ?? ''} · {r.residual.value}
					</Badge>
				{/if}
				{#if r.overAppetite}<Badge tone="danger">Above appetite</Badge>{/if}
				{#if r.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto flex gap-2">
				<form method="POST" action="?/review" use:enhance={toasted()}>
					<Button type="submit">Mark Reviewed</Button>
				</form>
				<Button variant="danger" onclick={() => (removing = true)}>Delete</Button>
			</div>
		{/if}
	</div>

	<Card
		title="The Risk"
		description="Next review {r.nextReviewOn}, every {r.reviewIntervalDays} days."
	>
		<form method="POST" action="?/save" class="grid gap-3 sm:grid-cols-2" use:enhance={toasted()}>
			<input type="hidden" name="version" value={r.version} />
			<input type="hidden" name="orgId" value={r.orgId} />
			<fieldset class="contents" disabled={!data.canManage}>
				<Field label="Title" for="title" class="sm:col-span-2">
					<Input id="title" name="title" required maxlength={300} value={r.title} />
				</Field>
				<Field label="Description" for="description" class="sm:col-span-2">
					<textarea id="description" name="description" rows="3" maxlength={10000} class={textarea}
						>{r.description ?? ''}</textarea
					>
				</Field>
				<Field label="Program" for="program">
					<Select
						id="program"
						name="programId"
						value={r.programId ?? ''}
						options={[{ value: '', label: 'None' }, ...data.programs]}
					/>
				</Field>
				<Field label="Vendor" for="vendor">
					<Select
						id="vendor"
						name="vendorId"
						value={r.vendorId ?? ''}
						options={[
							{ value: '', label: 'None' },
							...(r.vendorId && !data.vendors.some((x) => x.value === r.vendorId)
								? [{ value: r.vendorId, label: r.vendorName ?? 'Vendor' }]
								: []),
							...data.vendors
						]}
					/>
				</Field>
				<Field label="Category" for="category">
					<Select
						id="category"
						name="category"
						value={r.category ?? ''}
						options={picklistOptions(data.categories, r.category)}
					/>
				</Field>
				<Field label="Inherent likelihood" for="il">
					<Select
						id="il"
						name="inherentLikelihood"
						value={String(r.inherent.likelihood)}
						options={levels(data.matrix?.likelihood)}
					/>
				</Field>
				<Field label="Inherent impact" for="ii">
					<Select
						id="ii"
						name="inherentImpact"
						value={String(r.inherent.impact)}
						options={levels(data.matrix?.impact)}
					/>
				</Field>
				<Field label="Residual likelihood" for="rl" hint="After treatment.">
					<Select
						id="rl"
						name="residualLikelihood"
						value={r.residual ? String(r.residual.likelihood) : ''}
						options={[{ value: '', label: 'Not scored' }, ...levels(data.matrix?.likelihood)]}
					/>
				</Field>
				<Field label="Residual impact" for="ri">
					<Select
						id="ri"
						name="residualImpact"
						value={r.residual ? String(r.residual.impact) : ''}
						options={[{ value: '', label: 'Not scored' }, ...levels(data.matrix?.impact)]}
					/>
				</Field>
				<Field label="Treatment" for="treatment">
					<Select
						id="treatment"
						name="treatment"
						bind:value={treatment}
						options={[...TREATMENTS]}
					/>
				</Field>
				<Field label="Status" for="risk-status">
					<Select
						id="risk-status"
						name="status"
						value={r.status}
						options={RISK_STATUSES.filter((s) => s.value !== 'accepted' || r.status === 'accepted')}
					/>
				</Field>
				{#if treatment === 'transfer'}
					<Field label="Transferred to" for="transferred" class="sm:col-span-2">
						<Input
							id="transferred"
							name="transferredTo"
							required
							maxlength={300}
							value={r.transferredTo ?? ''}
							placeholder="Cyber insurance: Acme Mutual, policy 1234"
						/>
					</Field>
				{/if}
				<Field label="Treatment plan" for="plan" class="sm:col-span-2">
					<textarea id="plan" name="treatmentPlan" rows="3" maxlength={10000} class={textarea}
						>{r.treatmentPlan ?? ''}</textarea
					>
				</Field>
				<Field label="Yearly loss, low" for="ale-low" hint="Optional estimate, {r.currency}.">
					<Input
						id="ale-low"
						name="annualLossLow"
						inputmode="decimal"
						value={r.annualLossLow ?? ''}
					/>
				</Field>
				<Field label="Yearly loss, high" for="ale-high">
					<Input
						id="ale-high"
						name="annualLossHigh"
						inputmode="decimal"
						value={r.annualLossHigh ?? ''}
					/>
				</Field>
				<Field label="Owner" for="owner">
					<Select
						id="owner"
						name="ownerId"
						value={r.ownerId ?? ''}
						options={[
							{ value: '', label: 'Nobody' },
							...(r.ownerId && r.ownerId !== data.me
								? [{ value: r.ownerId, label: r.ownerName ?? 'Current owner' }]
								: []),
							{ value: data.me, label: 'Me' }
						]}
					/>
				</Field>
				<Field label="Review every (days)" for="interval">
					<Input
						id="interval"
						name="reviewIntervalDays"
						type="number"
						min="7"
						max="1095"
						value={String(r.reviewIntervalDays)}
					/>
				</Field>
				<fieldset class="sm:col-span-2">
					<legend class="mb-1 text-sm font-medium text-fg">Controls that treat it</legend>
					<div
						class="flex max-h-40 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
					>
						{#each data.controls as c (c.id)}
							<label class="flex items-center gap-2 text-sm text-fg">
								<input
									type="checkbox"
									name="controlIds"
									value={c.id}
									checked={r.controls.some((x) => x.id === c.id)}
								/>
								<span class="font-mono">{c.ref}</span>
								{c.name}
							</label>
						{:else}
							<span class="text-sm text-fg-muted">No controls yet.</span>
						{/each}
					</div>
				</fieldset>
				{#if data.assets.length > 0}
					<fieldset class="sm:col-span-2">
						<legend class="mb-1 text-sm font-medium text-fg">Assets it affects</legend>
						<div
							class="flex max-h-40 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
						>
							{#each data.assets as a (a.value)}
								<label class="flex items-center gap-2 text-sm text-fg">
									<input
										type="checkbox"
										name="assetIds"
										value={a.value}
										checked={r.assets.some((x) => x.id === a.value)}
									/>
									{a.label}
								</label>
							{/each}
						</div>
					</fieldset>
				{:else}
					{#each r.assets as a (a.id)}<input type="hidden" name="assetIds" value={a.id} />{/each}
				{/if}
			</fieldset>
			{#if data.canManage}
				<div class="sm:col-span-2"><Button type="submit" variant="primary">Save</Button></div>
			{/if}
		</form>
	</Card>

	<Card
		title="Client Acceptance"
		description="When the client chooses not to fix it, ask a named contact to accept the risk in their portal. It lapses on a date, and the risk comes back for review."
	>
		{#if data.acceptances.length > 0}
			<ul class="mb-4 divide-y divide-border" aria-label="Acceptances">
				{#each data.acceptances as a (a.id)}
					<li class="flex flex-wrap items-start gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<p class="text-sm text-fg">{a.statement}</p>
							<p class="text-xs text-fg-subtle">
								{a.contactName ?? 'Contact'} · until {a.expiresOn}{#if a.signerName}
									· signed {a.signerName}{/if}{#if a.reason}
									· “{a.reason}”{/if}
							</p>
						</div>
						<Badge
							tone={a.status === 'accepted'
								? 'success'
								: a.status === 'requested'
									? 'info'
									: 'neutral'}
						>
							{STATUS[a.status] ?? a.status}
						</Badge>
						{#if data.canManage && (a.status === 'requested' || a.status === 'accepted')}
							<form method="POST" action="?/withdraw" use:enhance={toasted()}>
								<input type="hidden" name="acceptanceId" value={a.id} />
								<Button size="sm" variant="ghost" type="submit">Withdraw</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if data.canManage && !open}
			{#if data.contacts.length === 0}
				<p class="text-sm text-fg-muted">The organization has no contacts to ask.</p>
			{:else}
				<form
					method="POST"
					action="?/requestAcceptance"
					class="grid gap-3 sm:grid-cols-2"
					use:enhance={toasted()}
				>
					<Field label="Ask" for="acc-contact">
						<Select id="acc-contact" name="contactId" options={data.contacts} />
					</Field>
					<Field label="Until" for="acc-until">
						<Input id="acc-until" name="expiresOn" type="date" required value={inAYear()} />
					</Field>
					<Field
						label="The risk, in business terms"
						for="acc-statement"
						class="sm:col-span-2"
						hint="What could happen, what it could cost, and what fixing it would take."
					>
						<textarea
							id="acc-statement"
							name="statement"
							rows="3"
							required
							maxlength={4000}
							class={textarea}></textarea>
					</Field>
					<div class="sm:col-span-2"><Button type="submit">Ask Them to Accept It</Button></div>
				</form>
			{/if}
		{/if}
	</Card>
</div>

<Dialog
	bind:open={removing}
	title="Delete This Risk?"
	description="Its history goes with it. To keep a record, close it instead."
>
	<form id="remove-form" method="POST" action="?/remove" use:enhance={toasted()}></form>
	{#snippet footer()}
		<Button onclick={() => (removing = false)}>Cancel</Button>
		<Button type="submit" form="remove-form" variant="danger">Delete It</Button>
	{/snippet}
</Dialog>
