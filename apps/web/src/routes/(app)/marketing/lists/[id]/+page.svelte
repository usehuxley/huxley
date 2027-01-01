<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { resolve } from '$app/paths';
	import { UserPlus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		Input,
		SearchBox,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import ContactPicker from '#lib/marketing/ContactPicker.svelte';
	import { COMPANY_STATUSES, CONSENT, RELATIONSHIPS, label } from '#lib/marketing/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let l = $derived(data.list);
	let f = $derived(l.filter);
	let dynamic = $derived(l.kind === 'dynamic');
	let selected = $state<string[]>([]);
	let adding = $state(false);
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	const box = 'max-h-48 overflow-y-auto rounded-card border border-border p-2';

	const contactView = new TableView(() => data.contacts, {
		contact: (c) => c.name,
		jobTitle: (c) => c.jobTitle,
		company: (c) => c.orgName,
		consent: (c) => c.consent && label(CONSENT, c.consent)
	});
</script>

<PageTitle title={`${l.name} · Marketing`} />

{#snippet checks(
	name: string,
	options: readonly { value: string; label: string }[],
	on: string[] | undefined
)}
	{#each options as o (o.value)}
		<label class="flex items-center gap-2 py-0.5 text-sm text-fg">
			<input type="checkbox" {name} value={o.value} checked={(on ?? []).includes(o.value)} />
			{o.label}
		</label>
	{/each}
{/snippet}

<div class="flex flex-col gap-6">
	<div>
		<a href={resolve('/(app)/marketing/lists')} class="text-sm text-fg-muted hover:text-fg">
			← Lists
		</a>
		<div class="mt-2 flex flex-wrap items-start justify-between gap-3">
			<div>
				<h1 class="text-2xl font-extrabold tracking-tight text-fg">{l.name}</h1>
				<div class="mt-2 flex items-center gap-2">
					<Badge tone={dynamic ? 'info' : 'neutral'}>{dynamic ? 'Dynamic' : 'Static'}</Badge>
					<span class="text-sm text-fg-muted">
						{dynamic ? `${data.count ?? 0} match now` : `${l.size ?? 0} contacts`} · {l.orgName}
					</span>
				</div>
			</div>
			{#if data.canManage && !dynamic}
				<Button variant="primary" onclick={() => (adding = true)}>
					<UserPlus size={16} /> Add Contacts
				</Button>
			{/if}
		</div>
	</div>

	<Card title={dynamic ? 'Filter' : 'Details'}>
		<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={toasted()}>
			<input type="hidden" name="version" value={l.version} />
			<input type="hidden" name="kind" value={l.kind} />
			<fieldset disabled={!data.canManage} class="flex flex-col gap-4">
				<div class="grid gap-4 sm:grid-cols-2">
					<Field label="Name" for="name">
						<Input id="name" name="name" required maxlength={200} value={l.name} />
					</Field>
					<Field label="Description" for="description">
						<Input id="description" name="description" maxlength={2000} value={l.description} />
					</Field>
				</div>
				{#if dynamic}
					<p class="text-sm text-fg-muted">
						Contacts of {l.orgName} and the organizations below it who match every part you set.
					</p>
					<div class="grid gap-4 sm:grid-cols-3">
						<fieldset>
							<legend class="mb-1 text-sm font-semibold text-fg">Relationship</legend>
							{@render checks('relationships', RELATIONSHIPS, f.relationships)}
						</fieldset>
						<fieldset>
							<legend class="mb-1 text-sm font-semibold text-fg">Company status</legend>
							{@render checks('companyStatuses', COMPANY_STATUSES, f.companyStatuses)}
						</fieldset>
						<fieldset class="flex flex-col gap-2">
							<legend class="mb-1 text-sm font-semibold text-fg">Contacts</legend>
							<label class="flex items-center gap-2 text-sm text-fg">
								<input type="checkbox" name="withEmail" checked={f.withEmail ?? false} />
								With an email address
							</label>
							<label class="flex items-center gap-2 text-sm text-fg">
								<input type="checkbox" name="optedInOnly" checked={f.optedInOnly ?? false} />
								Who opted in
							</label>
							<Field label="Job title contains" for="jobTitle">
								<Input id="jobTitle" name="jobTitle" maxlength={200} value={f.jobTitle ?? ''} />
							</Field>
						</fieldset>
					</div>
					<div class="grid gap-4 sm:grid-cols-3">
						<fieldset>
							<legend class="mb-1 text-sm font-semibold text-fg">Companies</legend>
							<div class={box}>{@render checks('orgIds', data.companies, f.orgIds)}</div>
						</fieldset>
						<fieldset>
							<legend class="mb-1 text-sm font-semibold text-fg">Company tags</legend>
							<div class={box}>
								{@render checks('companyTagIds', data.tags, f.companyTagIds)}
								{#if data.tags.length === 0}<p class="text-xs text-fg-subtle">No tags yet.</p>{/if}
							</div>
						</fieldset>
						<fieldset>
							<legend class="mb-1 text-sm font-semibold text-fg">Contact tags</legend>
							<div class={box}>
								{@render checks('contactTagIds', data.tags, f.contactTagIds)}
								{#if data.tags.length === 0}<p class="text-xs text-fg-subtle">No tags yet.</p>{/if}
							</div>
						</fieldset>
					</div>
				{/if}
			</fieldset>
			{#if data.canManage}
				<div class="flex justify-between gap-2">
					<Button type="submit" variant="primary">Save</Button>
					<Button type="submit" formaction="?/delete" variant="ghost">Delete List</Button>
				</div>
			{/if}
		</form>
	</Card>

	<div class="flex flex-col gap-3">
		<div class="flex flex-wrap items-center gap-2" role="search">
			<h2 class="mr-2 text-lg font-bold text-fg">{dynamic ? 'Who Matches' : 'Contacts'}</h2>
			<SearchBox
				label="Search contacts"
				placeholder="Name, email or company"
				class="w-64"
				bind:value={query}
				oninput={searchSoon}
				onsubmit={(q: string) => refilter({ q })}
			/>
		</div>
		{#if data.contacts.length === 0}
			<EmptyState
				title="No Contacts"
				description={dynamic
					? 'No one matches the filter yet.'
					: 'Add contacts to the list, then add the list to a campaign.'}
			/>
		{:else}
			<form method="POST" action="?/remove" use:enhance={toasted(() => (selected = []))}>
				{#if data.canManage && !dynamic}
					<Button type="submit" variant="ghost" class="mb-2" disabled={selected.length === 0}>
						Remove ({selected.length})
					</Button>
				{/if}
				{#each selected.filter((id) => !contactView.shown.some((c) => c.contactId === id)) as id (id)}
					<!-- Picked on another page of the table. -->
					<input type="hidden" name="contactId" value={id} />
				{/each}
				<Table view={contactView} noun="contacts" aria-label="Contacts">
					<thead>
						<tr>
							{#if data.canManage && !dynamic}<Th class="w-8">
									<span class="sr-only">Select</span>
								</Th>{/if}
							<Th sort="contact">Contact</Th>
							<Th sort="jobTitle">Job title</Th>
							<Th sort="company">Company</Th>
							<Th sort="consent">Consent</Th>
						</tr>
					</thead>
					<tbody>
						{#each contactView.shown as c (c.contactId)}
							<tr>
								{#if data.canManage && !dynamic}
									<td>
										<input
											type="checkbox"
											name="contactId"
											value={c.contactId}
											aria-label="Select {c.name}"
											checked={selected.includes(c.contactId)}
											onchange={(e) =>
												(selected = e.currentTarget.checked
													? [...selected, c.contactId]
													: selected.filter((id) => id !== c.contactId))}
										/>
									</td>
								{/if}
								<td>
									<a data-row-link href={resolve('/(app)/contacts/[id]', { id: c.contactId })}>
										{c.name}
									</a>
									{#if c.email}<span class="block text-xs text-fg-subtle">{c.email}</span>{/if}
								</td>
								<td class="text-fg-muted">{c.jobTitle ?? ''}</td>
								<td class="text-fg-muted">{c.orgName}</td>
								<td class="text-fg-muted">
									{c.consent ? label(CONSENT, c.consent) : 'Not recorded'}
								</td>
							</tr>
						{/each}
					</tbody>
				</Table>
			</form>
		{/if}
	</div>
</div>

<Dialog bind:open={adding} title="Add Contacts">
	<form id="add-form" method="POST" action="?/add" use:enhance={toasted(() => (adding = false))}>
		<ContactPicker orgId={l.orgId} />
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="add-form" variant="primary">Add Chosen</Button>
	{/snippet}
</Dialog>
