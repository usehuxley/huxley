<script lang="ts">
	import { enhance } from '$app/forms';
	import PageTitle from '#lib/PageTitle.svelte';
	import { Badge, Button, EmptyState } from '@usehuxley/ui';
	import { RECIPIENT_STATUSES, day, label, recipientTone } from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title="My Signatures" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">My Signatures</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			Documents waiting for your signature, and ones you’ve signed.
		</p>
	</div>
	{#if form && 'message' in form && form.message}
		<p class="text-sm text-danger" role="alert">{form.message}</p>
	{/if}
	{#if data.documents.length === 0}
		<EmptyState
			title="Nothing to Sign"
			description="Documents sent to you for signature show here."
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="My signatures">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Document</th>
						<th scope="col" class="px-4 py-2.5">From</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Sign By</th>
						<th scope="col" class="px-4 py-2.5"></th>
					</tr>
				</thead>
				<tbody>
					{#each data.documents as d (d.recipientId)}
						<tr class="border-b border-border last:border-0">
							<td class="px-4 py-2.5 font-semibold text-fg">{d.title}</td>
							<td class="px-4 py-2.5 text-fg-muted">{d.sender ?? ''} · {d.orgName}</td>
							<td class="px-4 py-2.5">
								{#if d.completed}
									<Badge tone="success">Signed by Everyone</Badge>
								{:else}
									<Badge tone={recipientTone(d.status)}>
										{label(RECIPIENT_STATUSES, d.status)}
									</Badge>
								{/if}
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{d.completed ? '' : day(d.expiresAt)}</td>
							<td class="px-4 py-2.5 text-right">
								<!-- Enhanced: the page's form-action CSP would block a plain
								     form whose answer redirects to the portal. -->
								<form
									method="POST"
									action="?/open"
									use:enhance={() =>
										async ({ result, update }) => {
											if (result.type === 'redirect') window.location.assign(result.location);
											else await update();
										}}
								>
									<input type="hidden" name="recipient" value={d.recipientId} />
									<Button
										type="submit"
										size="sm"
										variant={d.completed || d.status === 'signed' ? 'secondary' : 'primary'}
									>
										{d.completed || d.status === 'signed' ? 'Open' : 'Review and Sign'}
									</Button>
								</form>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>
