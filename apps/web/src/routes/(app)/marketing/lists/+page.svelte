<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let adding = $state(false);
	let errors = $derived(form?.errors ?? {});
	$effect(() => {
		if (form?.message) adding = true;
	});

	const view = new TableView(() => data.lists, {
		list: (l) => l.name,
		kind: (l) => l.kind,
		contacts: (l) => l.size,
		organization: (l) => l.orgName
	});
</script>

<PageTitle title="Lists · Marketing" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/marketing/campaigns')} class="text-sm text-fg-muted hover:text-fg">
				← Campaigns
			</a>
			<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">Lists</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Who campaigns are for: contacts picked by hand, or everyone matching a filter.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> New List
				</Button>
			</div>
		{/if}
	</div>

	{#if data.lists.length === 0}
		<EmptyState
			title="No Lists"
			description="Make a static list of contacts, or a dynamic one, such as every prospect’s IT manager."
		/>
	{:else}
		<Table {view} noun="lists" aria-label="Lists">
			<thead>
				<tr>
					<Th sort="list">List</Th>
					<Th sort="kind">Kind</Th>
					<Th sort="contacts" align="right">Contacts</Th>
					<Th sort="organization">Organization</Th>
				</tr>
			</thead>
			<tbody>
				{#each view.shown as l (l.id)}
					<tr>
						<td>
							<a data-row-link href={resolve('/(app)/marketing/lists/[id]', { id: l.id })}>
								{l.name}
							</a>
							{#if l.description}
								<span class="block text-xs text-fg-subtle">{l.description}</span>
							{/if}
						</td>
						<td>
							<Badge tone={l.kind === 'dynamic' ? 'info' : 'neutral'}>
								{l.kind === 'dynamic' ? 'Dynamic' : 'Static'}
							</Badge>
						</td>
						<td class="text-right tabular-nums">{l.size ?? '—'}</td>
						<td class="text-fg-muted">{l.orgName}</td>
					</tr>
				{/each}
			</tbody>
		</Table>
	{/if}
</div>

<Dialog bind:open={adding} title="New List">
	<form id="list-form" method="POST" action="?/create" class="flex flex-col gap-4" use:enhance>
		{#if data.providers.length > 1}
			<Field label="Organization" for="orgId">
				<Select id="orgId" name="orgId" options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={data.providers[0]?.value ?? ''} />
		{/if}
		<Field label="Name" for="name" error={errors.name}>
			<Input id="name" name="name" required maxlength={200} />
		</Field>
		<Field label="Description" for="description" error={errors.description}>
			<Input id="description" name="description" maxlength={2000} />
		</Field>
		<Field label="Kind" for="kind">
			<Select
				id="kind"
				name="kind"
				value="static"
				options={[
					{ value: 'static', label: 'Static: contacts you add' },
					{ value: 'dynamic', label: 'Dynamic: everyone matching a filter' }
				]}
			/>
		</Field>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="list-form" variant="primary">Add List</Button>
	{/snippet}
</Dialog>
