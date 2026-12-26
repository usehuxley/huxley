<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { enhance } from '#lib/enhance.ts';
	import type { SubmitFunction } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { LockKeyhole, Plus } from '@lucide/svelte';
	import { Badge, Button, EmptyState, Switch, toast } from '@usehuxley/ui';
	import { refilter } from '#lib/lists/query.ts';
	import SecretLinkDialog from '#lib/secret-links/SecretLinkDialog.svelte';
	import SecretRequestDialog from '#lib/secret-links/SecretRequestDialog.svelte';
	import { linkState, requestState } from '#lib/secret-links/options.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let creating = $state(false);
	let requesting = $state(false);
	const when = (s: string) => new Date(s).toLocaleString();

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			toast.push({
				title: (back as { message?: string } | undefined)?.message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
</script>

<PageTitle title="Secret Links" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="secret_links"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Secret Links</h1>
			<p class="mt-1 max-w-[70ch] text-sm text-fg-subtle">
				One-time links for passwords and other secrets. They open in the client portal and are
				deleted once used up or out of time.
			</p>
		</div>
		{#if data.canCreate}
			<div class="ml-auto flex gap-2">
				<Button onclick={() => (requesting = true)}>
					<LockKeyhole size={16} /> Request a Secret
				</Button>
				<Button variant="primary" onclick={() => (creating = true)}>
					<Plus size={16} /> New Secret Link
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-6 text-sm text-fg">
		<label class="flex items-center gap-2">
			<Switch
				checked={data.live}
				onchange={(e: Event) =>
					refilter({ live: (e.currentTarget as HTMLInputElement).checked ? '1' : undefined })}
			/>
			Live only
		</label>
		<label class="flex items-center gap-2">
			<Switch
				checked={data.mine}
				onchange={(e: Event) =>
					refilter({ mine: (e.currentTarget as HTMLInputElement).checked ? '1' : undefined })}
			/>
			Mine only
		</label>
	</div>

	{#if data.links.length === 0}
		<EmptyState
			title="No Secret Links"
			description="Make one to send a password without putting it in an email or a ticket."
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Secret links">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Link</th>
						<th scope="col" class="px-4 py-2.5">For</th>
						<th scope="col" class="px-4 py-2.5">State</th>
						<th scope="col" class="px-4 py-2.5">Views</th>
						<th scope="col" class="px-4 py-2.5">Expires</th>
						<th scope="col" class="px-4 py-2.5"><span class="sr-only">Actions</span></th>
					</tr>
				</thead>
				<tbody>
					{#each data.links as l (l.id)}
						{@const state = linkState(l)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/secret-links/[id]', { id: l.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{l.label || 'Secret link'}
								</a>
								<span class="block text-xs text-fg-subtle">
									{l.createdByName ?? (l.runId ? 'A workflow' : 'Someone')} · {when(l.createdAt)}
								</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">
								{l.orgName}{l.contactName ? ` · ${l.contactName}` : ''}
							</td>
							<td class="px-4 py-2.5"><Badge tone={state.tone}>{state.label}</Badge></td>
							<td class="px-4 py-2.5 font-mono text-fg-muted tabular-nums">
								{l.views} / {l.maxViews}
							</td>
							<td class="px-4 py-2.5 whitespace-nowrap text-fg-muted">
								{l.expiredAt ? when(l.expiredAt) : when(l.expiresAt)}
							</td>
							<td class="px-4 py-2.5 text-right">
								{#if state.label === 'Live'}
									<form method="POST" action="?/expire" use:enhance={said}>
										<input type="hidden" name="id" value={l.id} />
										<Button size="sm" type="submit">Expire</Button>
									</form>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

{#if data.requests.length > 0}
	<section class="mt-6 flex flex-col gap-3">
		<h2 class="text-base font-bold text-fg">Requests</h2>
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Secret requests">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Request</th>
						<th scope="col" class="px-4 py-2.5">For</th>
						<th scope="col" class="px-4 py-2.5">State</th>
						<th scope="col" class="px-4 py-2.5">Expires</th>
					</tr>
				</thead>
				<tbody>
					{#each data.requests as r (r.id)}
						{@const state = requestState(r)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/secret-links/requests/[id]', { id: r.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{r.label || r.message || 'Secret request'}
								</a>
								<span class="block text-xs text-fg-subtle">
									{r.createdByName ?? 'Someone'} · {when(r.createdAt)}
								</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">
								{r.orgName}{r.contactName ? ` · ${r.contactName}` : ''}{r.vaultItemName
									? ` · ${r.vaultItemName}`
									: ''}
							</td>
							<td class="px-4 py-2.5"><Badge tone={state.tone}>{state.label}</Badge></td>
							<td class="px-4 py-2.5 whitespace-nowrap text-fg-muted">
								{r.closedAt ? when(r.closedAt) : when(r.expiresAt)}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</section>
{/if}

<SecretRequestDialog
	bind:open={requesting}
	settings={data.settings}
	orgs={data.orgs}
	onMade={() => invalidateAll()}
/>

<SecretLinkDialog
	bind:open={creating}
	settings={data.settings}
	orgs={data.orgs}
	onMade={() => invalidateAll()}
/>
