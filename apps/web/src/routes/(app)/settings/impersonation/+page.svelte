<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ImpersonateDialog from '#lib/impersonation/ImpersonateDialog.svelte';
	import NotWhileImpersonating from '#lib/impersonation/NotWhileImpersonating.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Search, VenetianMask } from '@lucide/svelte';
	import { Badge, Button, Card, Input, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let target = $state<{ id: string; name: string } | null>(null);
	let dialogOpen = $state(false);

	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});

	function impersonate(id: string, name: string) {
		target = { id, name };
		dialogOpen = true;
	}

	const ended: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update();
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			toast.push({
				title: (back as { message?: string } | undefined)?.message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
</script>

<PageTitle title="Impersonation · Settings" />

{#if data.blocked}
	<Card>
		<NotWhileImpersonating
			title="Impersonation Isn’t Available While Impersonating"
			why="You can’t start another impersonation, or see or end others, while you’re viewing as someone else. End this one first."
		/>
	</Card>
{:else}
	{#if data.canImpersonate}
		<Card
			title="Impersonate a Staff Member"
			description="Only people you may impersonate are listed: all their roles are where you hold user:impersonate, and they hold nothing you don’t. Owners, service accounts and disabled people never are. To open the portal as a client’s contact, use Open the Portal on the contact’s page."
		>
			<form method="GET" class="mb-3 flex gap-2" role="search">
				<label for="impersonation-q" class="sr-only">Search by name or email</label>
				<Input
					id="impersonation-q"
					name="q"
					value={data.q}
					placeholder="Search by name or email"
					class="w-64"
				/>
				<Button type="submit" size="md"><Search size={15} /> Search</Button>
			</form>
			{#if data.candidates.length === 0}
				<p class="text-sm text-fg-muted">
					{data.q
						? 'No one matching that you may impersonate.'
						: 'There’s no one you may impersonate.'}
				</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border" aria-label="People you may impersonate">
					{#each data.candidates as person (person.id)}
						<li class="flex items-center justify-between gap-3 py-2 text-sm">
							<span class="min-w-0">
								<span class="block text-fg">{person.displayName}</span>
								<span class="block truncate text-xs text-fg-muted">{person.email}</span>
							</span>
							<Button
								size="sm"
								variant="secondary"
								onclick={() => impersonate(person.id, person.displayName)}
							>
								<VenetianMask size={14} /> Impersonate
							</Button>
						</li>
					{/each}
				</ul>
				{#if data.candidates.length >= 25}
					<p class="mt-2 text-xs text-fg-muted">The first 25 are shown. Search to find others.</p>
				{/if}
			{/if}
		</Card>
	{/if}

	<Card
		title="Active Impersonations"
		description={data.active.everyone
			? 'Everyone’s impersonations going on now. Force End stops one at once; it’s recorded in the audit log as ended by you.'
			: 'Your impersonations going on now, in any tab or browser.'}
	>
		{#if data.active.items.length === 0}
			<p class="text-sm text-fg-muted">None right now.</p>
		{:else}
			<div class="overflow-x-auto">
				<table class="w-full text-left text-sm">
					<thead class="border-b border-border text-xs tracking-wide text-fg-muted uppercase">
						<tr>
							<th scope="col" class="py-2 pr-4 font-medium">Who</th>
							<th scope="col" class="py-2 pr-4 font-medium">Viewing As</th>
							<th scope="col" class="py-2 pr-4 font-medium">Reason</th>
							<th scope="col" class="py-2 pr-4 font-medium">Started</th>
							<th scope="col" class="py-2 pr-4 font-medium">Ends</th>
							<th scope="col" class="py-2 font-medium"><span class="sr-only">Actions</span></th>
						</tr>
					</thead>
					<tbody>
						{#each data.active.items as imp (imp.id)}
							<tr class="border-b border-border align-top last:border-0">
								<td class="py-2 pr-4 text-fg">
									{imp.adminId === data.user.id ? 'You' : imp.adminName}
								</td>
								<td class="py-2 pr-4">
									<span class="text-fg">{imp.targetName ?? 'Someone deleted'}</span>
									{#if imp.targetType === 'portal_account'}
										<span class="mt-0.5 flex flex-wrap items-center gap-1 text-xs text-fg-muted">
											<Badge tone="info">Portal</Badge>
											{imp.orgName ?? ''}{imp.portalOpened ? '' : ' · link not opened yet'}
										</span>
									{/if}
								</td>
								<td class="max-w-xs py-2 pr-4 break-words text-fg-muted">{imp.reason}</td>
								<td class="py-2 pr-4 whitespace-nowrap text-fg-muted">
									{timeFormat.format(new Date(imp.startedAt))}
								</td>
								<td class="py-2 pr-4 whitespace-nowrap text-fg-muted">
									{timeFormat.format(new Date(imp.expiresAt))}
								</td>
								<td class="py-2 text-right whitespace-nowrap">
									<a
										class="mr-2 text-xs text-accent hover:underline"
										href="{resolve('/(app)/settings/audit')}?impersonationId={imp.id}"
									>
										Audit Log
									</a>
									<form method="POST" action="?/end" use:enhance={ended} class="inline">
										<input type="hidden" name="id" value={imp.id} />
										<Button type="submit" size="sm" variant="danger">
											{imp.adminId === data.user.id ? 'End' : 'Force End'}
										</Button>
									</form>
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	</Card>

	{#if target}
		<ImpersonateDialog bind:open={dialogOpen} target={{ userId: target.id }} name={target.name} />
	{/if}
{/if}
