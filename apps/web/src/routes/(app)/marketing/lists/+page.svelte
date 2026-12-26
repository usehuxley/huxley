<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let adding = $state(false);
	let errors = $derived(form?.errors ?? {});
	$effect(() => {
		if (form?.message) adding = true;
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
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Lists">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">List</th>
						<th scope="col" class="px-4 py-2.5">Kind</th>
						<th scope="col" class="px-4 py-2.5 text-right">Contacts</th>
						<th scope="col" class="px-4 py-2.5">Organization</th>
					</tr>
				</thead>
				<tbody>
					{#each data.lists as l (l.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/marketing/lists/[id]', { id: l.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{l.name}
								</a>
								{#if l.description}
									<span class="block text-xs text-fg-subtle">{l.description}</span>
								{/if}
							</td>
							<td class="px-4 py-2.5">
								<Badge tone={l.kind === 'dynamic' ? 'info' : 'neutral'}>
									{l.kind === 'dynamic' ? 'Dynamic' : 'Static'}
								</Badge>
							</td>
							<td class="px-4 py-2.5 text-right tabular-nums">{l.size ?? '—'}</td>
							<td class="px-4 py-2.5 text-fg-muted">{l.orgName}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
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
