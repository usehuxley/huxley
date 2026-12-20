<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Megaphone } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import { audienceText, severityLabel, severityTone } from '#lib/notifications/announcements.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let names = $derived(new Map(data.names));
	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
</script>

<PageTitle title="Sent Notifications" />

<div class="flex flex-col gap-6">
	<div class="flex items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Sent Notifications</h1>
			<p class="mt-1 text-fg-muted">Announcements sent to staff and client contacts.</p>
		</div>
		<Button href={resolve('/(app)/notifications/send')} variant="primary" size="sm">
			Send Notification
		</Button>
	</div>

	<Card>
		{#if data.sent.items.length === 0}
			<EmptyState title="Nothing sent yet" description="Send a notification to staff or clients.">
				{#snippet icon()}<Megaphone size={24} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Sent notifications">
				{#each data.sent.items as a (a.id)}
					{@const recipients = a.staffRecipients + a.clientRecipients}
					{@const reads = a.staffReads + a.clientReads}
					<li class="flex items-start justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex flex-wrap items-center gap-2 text-sm font-medium">
								<a
									href={resolve('/(app)/notifications/announcements/[id]', { id: a.id })}
									class="text-fg hover:underline"
								>
									{a.title}
								</a>
								<Badge tone={severityTone(a.severity)}>{severityLabel(a.severity)}</Badge>
							</p>
							<p class="mt-0.5 text-xs text-fg-muted">
								{timeFormat.format(new Date(a.createdAt))}
								{#if a.sentByName}· {a.sentByName}{:else if a.workflowName}· Workflow {a.workflowName}{/if}
								· {audienceText(a.audience, names)}
							</p>
						</div>
						<p class="shrink-0 text-right text-xs text-fg-muted">
							<span class="block text-sm text-fg">{recipients} sent</span>
							{reads} read
						</p>
					</li>
				{/each}
			</ul>
			{#if data.sent.nextCursor}
				<p class="mt-3 text-sm">
					<a
						href="{resolve('/(app)/notifications/sent')}?cursor={data.sent.nextCursor}"
						class="text-accent hover:underline"
					>
						Older
					</a>
				</p>
			{/if}
		{/if}
	</Card>
</div>
