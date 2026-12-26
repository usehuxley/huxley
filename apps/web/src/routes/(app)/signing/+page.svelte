<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		FilterMenu,
		Input,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { ENVELOPE_STATUSES, SOURCES, day, envelopeTone, label } from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status || data.orgId));
	let creating = $state(false);
	let busy = $state(false);
	let orgId = $state('');
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined, org: undefined });
	}
</script>

<PageTitle title="Signing" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="signing"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Signing</h1>
			<p class="mt-1 text-sm text-fg-subtle">Documents sent for signature, and where they stand.</p>
		</div>
		<div class="ml-auto flex gap-2">
			<Button href={resolve('/(app)/signing/templates')}>Templates</Button>
			{#if data.canSend}
				<Button variant="primary" onclick={() => (creating = true)}>
					<Plus size={16} /> New Envelope
				</Button>
			{/if}
		</div>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search envelopes"
			placeholder="Title, signer name or email"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...ENVELOPE_STATUSES]}
			selected={data.status ? [data.status] : []}
			onchange={(s: string[]) => refilter({ status: s[0] })}
		/>
		{#if data.orgs.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				single
				options={data.orgs}
				selected={data.orgId ? [data.orgId] : []}
				onchange={(s: string[]) => refilter({ org: s[0] })}
			/>
		{/if}
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>

	{#if data.envelopes.length === 0}
		<EmptyState
			title={filtering ? 'No Envelopes Match' : 'No Envelopes'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Upload a PDF or start from a template to send it for signature.'}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Envelopes">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Envelope</th>
						<th scope="col" class="px-4 py-2.5">For</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Signed</th>
						<th scope="col" class="px-4 py-2.5">Waiting On</th>
						<th scope="col" class="px-4 py-2.5 text-right">Sent</th>
					</tr>
				</thead>
				<tbody>
					{#each data.envelopes as e (e.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/signing/[id]', { id: e.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{e.title}
								</a>
								<span class="block text-xs text-fg-subtle">
									{SOURCES[e.sourceKind] ?? e.sourceKind}{e.createdByName
										? ` · ${e.createdByName}`
										: ''}
								</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{e.orgName}</td>
							<td class="px-4 py-2.5">
								<Badge tone={envelopeTone(e.status)}>{label(ENVELOPE_STATUSES, e.status)}</Badge>
							</td>
							<td class="px-4 py-2.5 font-mono text-fg-muted tabular-nums">
								{e.signed} / {e.signers}
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{e.waitingOn.join(', ')}</td>
							<td class="px-4 py-2.5 text-right whitespace-nowrap text-fg-muted">
								{day(e.sentAt)}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<Dialog
	bind:open={creating}
	title="New Envelope"
	description="Upload the PDF to send for signature."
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
		<div class="flex flex-col gap-1 text-sm font-medium text-fg">
			<label for="upload-org">For</label>
			<Select
				id="upload-org"
				name="orgId"
				bind:value={orgId}
				options={data.orgs}
				placeholder="Choose…"
				required
			/>
		</div>
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			Title
			<Input name="title" placeholder="The file's name" maxlength={200} />
		</label>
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
		{#if data.templates.length > 0}
			<p class="text-xs text-fg-muted">
				Or start from a template under <a
					class="text-accent hover:underline"
					href={resolve('/(app)/signing/templates')}
				>
					Templates
				</a>.
			</p>
		{/if}
		{#if form && 'message' in form && form.message}
			<p class="text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={busy}>Upload</Button>
		</div>
	</form>
</Dialog>
