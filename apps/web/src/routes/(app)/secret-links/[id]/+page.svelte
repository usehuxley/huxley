<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, toast } from '@usehuxley/ui';
	import { OUTCOMES, linkState } from '#lib/secret-links/options.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let link = $derived(data.detail);
	let state = $derived(linkState(link));
	const when = (s: string) => new Date(s).toLocaleString();

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'redirect') {
				toast.push({ title: 'Deleted.', tone: 'success' });
				return;
			}
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			toast.push({
				title: (back as { message?: string } | undefined)?.message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
</script>

<PageTitle title="{link.label || 'Secret Link'} · Secret Links" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/secret-links')} class="text-sm text-fg-subtle hover:text-accent">
				Secret Links
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				{link.label || 'Secret Link'}
				<Badge tone={state.tone}>{state.label}</Badge>
			</h1>
		</div>
		{#if data.detail.canManage}
			<div class="ml-auto flex gap-2">
				{#if data.detail.live}
					<form method="POST" action="?/expire" use:enhance={said}>
						<Button type="submit">Expire Now</Button>
					</form>
				{/if}
				<form method="POST" action="?/delete" use:enhance={said}>
					<Button type="submit" variant="danger">Delete</Button>
				</form>
			</div>
		{/if}
	</div>

	<Card title="Link">
		<dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5 text-sm">
			<dt class="text-fg-muted">For</dt>
			<dd class="text-fg">{link.orgName}</dd>
			{#if link.contactName}
				<dt class="text-fg-muted">Only</dt>
				<dd class="text-fg">{link.contactName}, signed in to the portal</dd>
			{/if}
			<dt class="text-fg-muted">Views</dt>
			<dd class="font-mono text-fg tabular-nums">{link.views} of {link.maxViews}</dd>
			<dt class="text-fg-muted">{link.expiredAt ? 'Expired' : 'Expires'}</dt>
			<dd class="text-fg">{when(link.expiredAt ?? link.expiresAt)}</dd>
			<dt class="text-fg-muted">Protected by</dt>
			<dd class="text-fg">
				{[
					link.hasPassphrase ? 'a passphrase' : null,
					link.retrievalStep ? 'a click to reveal' : null,
					link.contactId ? 'portal sign-in' : null
				]
					.filter(Boolean)
					.join(', ') || 'the link alone'}
			</dd>
			<dt class="text-fg-muted">Holds</dt>
			<dd class="text-fg">{link.hasFile ? 'Text and a file' : 'Text'}</dd>
			<dt class="text-fg-muted">Made</dt>
			<dd class="text-fg">
				{when(link.createdAt)} by {link.createdByName ?? (link.runId ? 'a workflow' : 'someone')}
			</dd>
			{#if link.runId}
				<dt class="text-fg-muted">Run</dt>
				<dd>
					<a
						href={resolve('/(app)/runs/[id]', { id: link.runId })}
						class="text-accent hover:underline"
					>
						See the run
					</a>
				</dd>
			{/if}
			{#if link.ticketId}
				<dt class="text-fg-muted">Ticket</dt>
				<dd>
					<a
						href={resolve('/(app)/tickets/[id]', { id: link.ticketId })}
						class="text-accent hover:underline"
					>
						See the ticket
					</a>
				</dd>
			{/if}
		</dl>
		<p class="mt-3 text-xs text-fg-muted">
			Huxley never had the link’s key, so the secret can’t be shown here. It’s deleted once the link
			is used up, expires or is expired by hand.
		</p>
	</Card>

	<Card title="Opened">
		{#if data.detail.opened.length === 0}
			<EmptyState title="Not Opened Yet" description="Each try at opening it shows here." />
		{:else}
			<table class="w-full text-left text-sm" aria-label="Tries at opening the link">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="py-2 pr-4">When</th>
						<th scope="col" class="py-2 pr-4">Outcome</th>
						<th scope="col" class="py-2 pr-4">IP Address</th>
						<th scope="col" class="py-2">Browser</th>
					</tr>
				</thead>
				<tbody>
					{#each data.detail.opened as v, i (i)}
						<tr class="border-b border-border last:border-0">
							<td class="py-2 pr-4 whitespace-nowrap text-fg">{when(v.at)}</td>
							<td class="py-2 pr-4 text-fg">{OUTCOMES[v.outcome] ?? v.outcome}</td>
							<td class="py-2 pr-4 font-mono text-xs text-fg-muted">{v.ip ?? ''}</td>
							<td
								class="max-w-[40ch] truncate py-2 text-xs text-fg-muted"
								title={v.userAgent ?? ''}
							>
								{v.userAgent ?? ''}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	</Card>
</div>
