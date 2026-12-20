<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import {
		SEVERITIES,
		reachText,
		type AnnouncementOption
	} from '#lib/notifications/announcements.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let options = $derived(data.options);
	let clients: 'none' | 'all' | 'some' = $state('none');
	let everyone = $state(false);
	let peopleFilter = $state('');
	let people = $derived(
		options.users.filter((u) =>
			`${u.name} ${u.detail ?? ''}`.toLowerCase().includes(peopleFilter.trim().toLowerCase())
		)
	);
	let sending = $state(false);
</script>

<PageTitle title="Send Notification" />

{#snippet choices(legend: string, name: string, items: AnnouncementOption[], hint?: string)}
	{#if items.length}
		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">{legend}</legend>
			{#if hint}<p class="text-xs text-fg-muted">{hint}</p>{/if}
			<div class="grid max-h-44 gap-1.5 overflow-y-auto sm:grid-cols-2">
				{#each items as item (item.id)}
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" {name} value={item.id} />
						<span class="truncate">{item.name}</span>
						{#if item.detail}<span class="truncate text-xs text-fg-muted">{item.detail}</span>{/if}
					</label>
				{/each}
			</div>
		</fieldset>
	{/if}
{/snippet}

<div class="flex max-w-3xl flex-col gap-6">
	<div class="flex items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Send Notification</h1>
			<p class="mt-1 text-fg-muted">
				Tell staff, client contacts in the portal, or both. It arrives in their notifications{options
					.clients.length
					? ', and as a banner in the portal'
					: ''}.
			</p>
		</div>
		<Button href={resolve('/(app)/notifications/sent')} size="sm" variant="ghost">
			Sent Notifications
		</Button>
	</div>

	<form
		method="POST"
		action="?/send"
		class="flex flex-col gap-6"
		use:enhance={({ formData }) => {
			// The banner's end is in the browser's time zone.
			formData.set('tzOffset', String(new Date().getTimezoneOffset()));
			sending = true;
			return async ({ update }) => {
				await update({ reset: false });
				sending = false;
			};
		}}
	>
		<Card title="Message">
			<div class="flex flex-col gap-4">
				<Field label="Title" for="title" required>
					<Input id="title" name="title" required maxlength={200} />
				</Field>
				<Field label="Message" for="body" hint="Markdown: **bold**, lists and links work.">
					<textarea
						id="body"
						name="body"
						rows="6"
						maxlength={20000}
						class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
					></textarea>
				</Field>
				<div class="grid gap-4 sm:grid-cols-2">
					<Field label="Link" for="link" hint="A page such as /tickets, or an https:// address.">
						<Input id="link" name="link" maxlength={2000} />
					</Field>
					<Field
						label="Severity"
						for="severity"
						hint="Critical reaches people even if they turned announcements off."
					>
						<Select
							id="severity"
							name="severity"
							value="info"
							options={SEVERITIES.map((s) => ({ value: s.value, label: s.label }))}
						/>
					</Field>
					<Field
						label="Banner Ends"
						for="expiresAt"
						hint="Optional: when the portal banner stops showing."
					>
						<Input id="expiresAt" name="expiresAt" type="datetime-local" />
					</Field>
					<label class="flex items-center gap-2 self-center text-sm text-fg">
						<input type="checkbox" name="email" />
						Also email it
					</label>
				</div>
			</div>
		</Card>

		{#if options.staff}
			<Card title="Staff">
				<div class="flex flex-col gap-4">
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" name="staffEveryone" bind:checked={everyone} />
						Everyone
					</label>
					{#if !everyone}
						{@render choices('Teams', 'team', options.teams)}
						{@render choices('Roles', 'role', options.roles, 'People holding the role anywhere.')}
						{#if options.users.length}
							<fieldset class="flex flex-col gap-2">
								<legend class="mb-1 text-sm font-medium text-fg">People</legend>
								<Input
									aria-label="Filter people"
									placeholder="Filter people"
									bind:value={peopleFilter}
								/>
								<div class="grid max-h-44 gap-1.5 overflow-y-auto sm:grid-cols-2">
									{#each options.users as user (user.id)}
										<label
											class="flex items-center gap-2 text-sm text-fg"
											class:hidden={!people.includes(user)}
										>
											<input type="checkbox" name="user" value={user.id} />
											<span class="truncate">{user.name}</span>
										</label>
									{/each}
								</div>
							</fieldset>
						{/if}
					{/if}
				</div>
			</Card>
		{/if}

		{#if options.clients.length}
			<Card title="Clients">
				<div class="flex flex-col gap-4">
					<fieldset class="flex flex-col gap-1.5">
						<legend class="mb-1 text-sm font-medium text-fg">Client Contacts in the Portal</legend>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="radio" name="clients" value="none" bind:group={clients} /> None
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="radio" name="clients" value="all" bind:group={clients} /> All clients
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="radio" name="clients" value="some" bind:group={clients} /> Specific clients
						</label>
					</fieldset>
					{#if clients === 'some'}
						{@render choices('Clients', 'org', options.clients, 'Their sub-organizations too.')}
					{/if}
					{#if clients !== 'none'}
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" name="adminsOnly" />
							Only client admins
						</label>
					{/if}
				</div>
			</Card>
		{/if}

		{#if form && 'message' in form && form.message}
			<p class="text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		{#if form && 'reach' in form && form.reach}
			<p class="text-sm text-fg" role="status">
				This reaches {reachText(form.reach.staff, form.reach.clients)}.
			</p>
		{/if}
		<!-- Send first, so Enter sends. -->
		<div class="flex flex-row-reverse items-center justify-start gap-2">
			<Button type="submit" variant="primary" disabled={sending}>Send</Button>
			<Button type="submit" variant="ghost" formaction="?/count" formnovalidate>
				Check Who It Reaches
			</Button>
		</div>
	</form>
</div>
