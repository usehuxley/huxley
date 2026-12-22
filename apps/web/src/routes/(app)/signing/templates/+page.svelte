<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Button, Dialog, EmptyState, Input, Select } from '@usehuxley/ui';
	import { day } from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let creating = $state(false);
	let busy = $state(false);
	// svelte-ignore state_referenced_locally
	let orgId = $state(data.orgs[0]?.value ?? '');
</script>

<PageTitle title="Templates · Signing" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/signing')} class="text-xs font-semibold text-accent hover:underline">
				Signing
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Templates</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Documents you send often, with their signers’ roles and fields in place.
			</p>
		</div>
		{#if data.canWrite}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (creating = true)}>
					<Plus size={16} /> New Template
				</Button>
			</div>
		{/if}
	</div>

	{#if data.templates.length === 0}
		<EmptyState
			title="No Templates"
			description="Upload a PDF as a template, or save a sent envelope as one."
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Templates">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Template</th>
						<th scope="col" class="px-4 py-2.5">Roles</th>
						<th scope="col" class="px-4 py-2.5">Owner</th>
						<th scope="col" class="px-4 py-2.5 text-right">Updated</th>
					</tr>
				</thead>
				<tbody>
					{#each data.templates as t (t.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/signing/templates/[id]', { id: t.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{t.name}
								</a>
								<span class="block text-xs text-fg-subtle">{t.documentName}</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{t.roles.map((r) => r.name).join(', ')}</td>
							<td class="px-4 py-2.5 text-fg-muted">{t.orgName}</td>
							<td class="px-4 py-2.5 text-right text-fg-muted">{day(t.updatedAt)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<Dialog
	bind:open={creating}
	title="New Template"
	description="Upload the PDF to make a template of."
>
	<form
		method="POST"
		action="?/upload"
		enctype="multipart/form-data"
		class="flex flex-col gap-3"
		use:enhance={() => {
			busy = true;
			return async ({ update }) => {
				await update();
				busy = false;
			};
		}}
	>
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			Name
			<Input name="name" maxlength={200} placeholder="The file's name" />
		</label>
		{#if data.orgs.length > 1}
			<div class="flex flex-col gap-1 text-sm font-medium text-fg">
				<label for="template-org">Owner</label>
				<Select id="template-org" name="orgId" bind:value={orgId} options={data.orgs} />
			</div>
		{:else}
			<input type="hidden" name="orgId" value={orgId} />
		{/if}
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			PDF
			<input
				type="file"
				name="file"
				accept="application/pdf,.pdf"
				required
				class="text-sm text-fg-muted"
			/>
		</label>
		{#if form && 'message' in form && form.message}
			<p class="text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={busy}>Upload</Button>
		</div>
	</form>
</Dialog>
