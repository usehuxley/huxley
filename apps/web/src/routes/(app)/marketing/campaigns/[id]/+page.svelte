<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { resolve } from '$app/paths';
	import { CircleDot, UserPlus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select,
		tray,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import ContactPicker from '#lib/marketing/ContactPicker.svelte';
	import CampaignFields from '#lib/marketing/CampaignFields.svelte';
	import {
		CAMPAIGN_KINDS,
		CAMPAIGN_STATUSES,
		CONSENT,
		EMAIL_STATUSES,
		MEMBER_STATUSES,
		campaignRef,
		campaignTone,
		emailTone,
		label,
		memberTone,
		money
	} from '#lib/marketing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let c = $derived(data.campaign);
	let sales = $derived(data.results.sales);
	let errors = $derived((form && 'errors' in form ? form.errors : undefined) ?? {});
	let selected = $state<string[]>([]);
	let allSelected = $derived(
		data.members.length > 0 && data.members.every((m) => selected.includes(m.contactId))
	);
	let adding = $state(false);
	let editing = $state(false);
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status));

	$effect(() => {
		tray.open({
			key: `campaign:${c.id}`,
			kind: 'other',
			href: `/marketing/campaigns/${c.id}`,
			title: c.name,
			subtitle: campaignRef(c.number)
		});
	});

	const day = (d: string | null | undefined) =>
		d ? new Date(`${d}T00:00`).toLocaleDateString() : '—';
	const count = (status: string) =>
		data.results.members.find((m) => m.status === status)?.count ?? 0;

	const memberView = new TableView(() => data.members, {
		contact: (m) => m.name,
		company: (m) => m.orgName,
		status: (m) => label(MEMBER_STATUSES, m.status),
		consent: (m) => m.consent && label(CONSENT, m.consent),
		note: (m) => m.note
	});
</script>

<PageTitle title={`${c.name} · Marketing`} />

<div class="flex flex-col gap-6">
	<div>
		<a href={resolve('/(app)/marketing/campaigns')} class="text-sm text-fg-muted hover:text-fg">
			← Campaigns
		</a>
		<div class="mt-2 flex flex-wrap items-start justify-between gap-3">
			<div class="min-w-0">
				<p class="font-mono text-[12.5px] text-fg-subtle">{campaignRef(c.number)} · {c.orgName}</p>
				<h1 class="mt-1 text-2xl font-extrabold tracking-tight text-balance text-fg">{c.name}</h1>
				<div class="mt-2 flex flex-wrap items-center gap-2">
					<Badge tone={campaignTone(c.status)}>{label(CAMPAIGN_STATUSES, c.status)}</Badge>
					<Badge>{label(CAMPAIGN_KINDS, c.kind)}</Badge>
					<span class="text-sm text-fg-muted">{day(c.startsOn)} to {day(c.endsOn)}</span>
					{#if c.ownerName}<span class="text-sm text-fg-muted">· {c.ownerName}</span>{/if}
				</div>
			</div>
			{#if data.canManage}
				<div class="flex gap-2">
					<Button onclick={() => (editing = true)}>Edit</Button>
					<Button variant="primary" onclick={() => (adding = true)}>
						<UserPlus size={16} /> Add Members
					</Button>
				</div>
			{/if}
		</div>
		{#if c.description}
			<p class="mt-3 max-w-3xl text-sm whitespace-pre-line text-fg-muted">{c.description}</p>
		{/if}
	</div>

	<div class="grid gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
		<div class="flex min-w-0 flex-col gap-4">
			<div class="flex flex-wrap items-center gap-2" role="search">
				<SearchBox
					label="Search members"
					placeholder="Name, email or company"
					class="w-64"
					bind:value={query}
					oninput={searchSoon}
					onsubmit={(q: string) => refilter({ q })}
				/>
				<FilterMenu
					label="Status"
					icon={CircleDot}
					single
					options={[...MEMBER_STATUSES]}
					selected={data.status ? [data.status] : []}
					onchange={(s: string[]) => refilter({ status: s[0] })}
				/>
			</div>

			{#if data.members.length === 0}
				<EmptyState
					title={filtering ? 'No members match' : 'No Members'}
					description={filtering
						? 'Try another search, or clear the filters.'
						: 'Add contacts one at a time, or everyone on a list.'}
				/>
			{:else}
				<form
					id="members-form"
					method="POST"
					action="?/status"
					use:enhance={toasted(() => (selected = []))}
				>
					{#if data.canManage}
						<div
							class="mb-3 flex flex-wrap items-end gap-2 rounded-card border border-border bg-surface-sunken p-3"
						>
							<Field label="Set status" for="bulk-status">
								<Select
									id="bulk-status"
									name="status"
									value="responded"
									options={[...MEMBER_STATUSES]}
								/>
							</Field>
							<Field label="Note" for="bulk-note" class="min-w-48 flex-1">
								<Input id="bulk-note" name="note" maxlength={2000} placeholder="Optional" />
							</Field>
							<Button type="submit" variant="primary" disabled={selected.length === 0}>
								Set Status ({selected.length})
							</Button>
							<Button
								type="submit"
								formaction="?/remove"
								variant="ghost"
								disabled={selected.length === 0}
							>
								Remove
							</Button>
						</div>
					{/if}
					{#each selected.filter((id) => !memberView.shown.some((m) => m.contactId === id)) as id (id)}
						<!-- Picked on another page of the table. -->
						<input type="hidden" name="contactId" value={id} />
					{/each}
					<Table view={memberView} noun="members" aria-label="Members">
						<thead>
							<tr>
								{#if data.canManage}
									<Th class="w-8">
										<input
											type="checkbox"
											aria-label="Select all"
											checked={allSelected}
											onchange={(e) =>
												(selected = e.currentTarget.checked
													? data.members.map((m) => m.contactId)
													: [])}
										/>
									</Th>
								{/if}
								<Th sort="contact">Contact</Th>
								<Th sort="company">Company</Th>
								<Th sort="status">Status</Th>
								<Th sort="consent">Consent</Th>
								<Th sort="note">Note</Th>
							</tr>
						</thead>
						<tbody>
							{#each memberView.shown as m (m.contactId)}
								<tr>
									{#if data.canManage}
										<td>
											<input
												type="checkbox"
												name="contactId"
												value={m.contactId}
												aria-label="Select {m.name}"
												checked={selected.includes(m.contactId)}
												onchange={(e) =>
													(selected = e.currentTarget.checked
														? [...selected, m.contactId]
														: selected.filter((id) => id !== m.contactId))}
											/>
										</td>
									{/if}
									<td>
										<a data-row-link href={resolve('/(app)/contacts/[id]', { id: m.contactId })}>
											{m.name}
										</a>
										{#if m.email}<span class="block text-xs text-fg-subtle">{m.email}</span>{/if}
									</td>
									<td class="text-fg-muted">{m.orgName}</td>
									<td>
										<Badge tone={memberTone(m.status)}>{label(MEMBER_STATUSES, m.status)}</Badge>
									</td>
									<td class="text-fg-muted">
										{m.consent ? label(CONSENT, m.consent) : 'Not recorded'}
									</td>
									<td class="text-fg-muted">{m.note ?? ''}</td>
								</tr>
							{/each}
						</tbody>
					</Table>
				</form>
			{/if}
		</div>

		<div class="flex flex-col gap-6">
			<Card title="Emails">
				{#if data.emails.length > 0}
					<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Emails">
						{#each data.emails as m (m.id)}
							<li class="flex items-center justify-between gap-3 py-2">
								<a
									href={resolve('/(app)/marketing/emails/[id]', { id: m.id })}
									class="min-w-0 truncate font-medium text-fg hover:text-accent"
								>
									{m.subject}
								</a>
								<span class="flex shrink-0 items-center gap-2">
									{#if m.status !== 'draft'}
										<span class="text-xs text-fg-subtle tabular-nums">{m.sent}/{m.recipients}</span>
									{/if}
									<Badge tone={emailTone(m.status)}>{label(EMAIL_STATUSES, m.status)}</Badge>
								</span>
							</li>
						{/each}
					</ul>
				{:else}
					<p class="text-sm text-fg-muted">No emails yet.</p>
				{/if}
				{#if data.canManage}
					<form method="POST" action="?/email" class="mt-3 flex items-end gap-2" use:enhance>
						<Field label="Subject" for="email-subject" class="flex-1">
							<Input id="email-subject" name="subject" required maxlength={300} />
						</Field>
						<Button type="submit">New Email</Button>
					</form>
				{/if}
			</Card>
			<Card title="Responses">
				<dl class="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 text-sm">
					<dt class="text-fg-muted">Members</dt>
					<dd class="text-right tabular-nums">{c.members}</dd>
					<dt class="text-fg-muted">Responded</dt>
					<dd class="text-right tabular-nums">{c.responded}</dd>
					{#each MEMBER_STATUSES.filter((s) => count(s.value) > 0) as s (s.value)}
						<dt class="pl-3 text-fg-subtle">{s.label}</dt>
						<dd class="text-right text-fg-muted tabular-nums">{count(s.value)}</dd>
					{/each}
				</dl>
			</Card>
			<Card title="Money">
				<dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
					<dt class="text-fg-muted">Budget</dt>
					<dd class="text-right font-mono tabular-nums">{money(c.budget, c.currency)}</dd>
					<dt class="text-fg-muted">Actual cost</dt>
					<dd class="text-right font-mono tabular-nums">{money(c.actualCost, c.currency)}</dd>
					<dt class="text-fg-muted">Expected revenue</dt>
					<dd class="text-right font-mono tabular-nums">
						{money(c.expectedRevenue, c.currency)}
					</dd>
				</dl>
			</Card>
			{#if sales}
				<Card
					title="Results"
					description="Leads and deals that name this campaign as their source."
				>
					<dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
						<dt class="text-fg-muted">Leads</dt>
						<dd class="text-right tabular-nums">{sales.leads}</dd>
						<dt class="text-fg-muted">Opportunities</dt>
						<dd class="text-right tabular-nums">
							{sales.opportunities}
							<span class="text-fg-subtle">
								({sales.open} open, {sales.won} won, {sales.lost} lost)
							</span>
						</dd>
						<dt class="text-fg-muted">Won</dt>
						<dd class="text-right font-mono tabular-nums">
							{money(sales.wonValue, sales.currency)}
						</dd>
						<dt class="text-fg-muted">Open pipeline</dt>
						<dd class="text-right font-mono tabular-nums">
							{money(sales.pipelineValue, sales.currency)}
						</dd>
						<dt class="text-fg-muted">Cost per lead</dt>
						<dd class="text-right font-mono tabular-nums">
							{sales.costPerLead ? money(sales.costPerLead, sales.currency) : '—'}
						</dd>
						<dt class="font-semibold text-fg">ROI</dt>
						<dd class="text-right font-mono font-semibold tabular-nums">
							{sales.roiPercent != null ? `${sales.roiPercent}%` : '—'}
						</dd>
					</dl>
					<p class="mt-3 text-xs text-fg-subtle">
						Values are first-year: one-time plus twelve months of recurring.
						{#if sales.otherCurrency > 0}
							{sales.otherCurrency} in another currency aren’t counted.
						{/if}
					</p>
				</Card>
			{/if}
		</div>
	</div>
</div>

<Dialog bind:open={editing} title="Edit Campaign">
	<form
		id="edit-form"
		method="POST"
		action="?/save"
		class="flex flex-col gap-4"
		use:enhance={toasted(() => (editing = false))}
	>
		<input type="hidden" name="version" value={c.version} />
		<CampaignFields values={c} people={data.people} {errors} />
	</form>
	{#snippet footer()}
		<Button type="submit" form="edit-form" formaction="?/delete" variant="ghost">Delete</Button>
		<Button onclick={() => (editing = false)}>Cancel</Button>
		<Button type="submit" form="edit-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={adding} title="Add Members">
	<div class="flex flex-col gap-5">
		{#if data.lists.length > 0}
			<form
				method="POST"
				action="?/add"
				class="flex items-end gap-2"
				use:enhance={toasted(() => (adding = false))}
			>
				<Field label="Everyone on a list" for="listId" class="flex-1">
					<Select id="listId" name="listId" options={data.lists} />
				</Field>
				<Button type="submit">Add List</Button>
			</form>
		{/if}
		<form
			id="add-form"
			method="POST"
			action="?/add"
			class="flex flex-col gap-2"
			use:enhance={toasted(() => (adding = false))}
		>
			<ContactPicker orgId={c.orgId} />
		</form>
	</div>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="add-form" variant="primary">Add Chosen</Button>
	{/snippet}
</Dialog>
