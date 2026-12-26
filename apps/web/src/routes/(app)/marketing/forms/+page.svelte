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

<PageTitle title="Sign-Up Forms · Marketing" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/marketing/campaigns')} class="text-sm text-fg-muted hover:text-fg">
				← Campaigns
			</a>
			<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Sign-Up Forms
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Public pages where people opt in to your email. Each sign-up keeps what they agreed to and
				when.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> New Form
				</Button>
			</div>
		{/if}
	</div>

	{#if data.forms.length === 0}
		<EmptyState
			title="No Sign-Up Forms"
			description="Make a form for a newsletter or an event, and link to it from your website."
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Sign-up forms">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Form</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Adds To</th>
						<th scope="col" class="px-4 py-2.5 text-right">Sign-Ups</th>
					</tr>
				</thead>
				<tbody>
					{#each data.forms as f (f.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/marketing/forms/[id]', { id: f.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{f.name}
								</a>
								<span class="block text-xs text-fg-subtle">{f.title}</span>
							</td>
							<td class="px-4 py-2.5">
								<Badge tone={f.active ? 'success' : 'neutral'}>{f.active ? 'On' : 'Off'}</Badge>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">
								{[f.listName, f.campaignName].filter(Boolean).join(', ') || '—'}
							</td>
							<td class="px-4 py-2.5 text-right tabular-nums">{f.signups}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<Dialog bind:open={adding} title="New Sign-Up Form">
	<form id="signup-form" method="POST" action="?/create" class="flex flex-col gap-4" use:enhance>
		{#if data.providers.length > 1}
			<Field label="Organization" for="orgId">
				<Select id="orgId" name="orgId" options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={data.providers[0]?.value ?? ''} />
		{/if}
		<Field label="Name" for="name" hint="For staff, e.g. Website newsletter." error={errors.name}>
			<Input id="name" name="name" required maxlength={200} />
		</Field>
		<Field label="Heading" for="title" hint="What people see at the top." error={errors.title}>
			<Input id="title" name="title" required maxlength={200} value="Get Our Newsletter" />
		</Field>
		<Field
			label="Consent Text"
			for="consentText"
			hint="By the box they tick: what they agree to."
			error={errors.consentText}
		>
			<Input
				id="consentText"
				name="consentText"
				required
				maxlength={2000}
				value="Email me news and offers. I can unsubscribe at any time."
			/>
		</Field>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="signup-form" variant="primary">Add Form</Button>
	{/snippet}
</Dialog>
