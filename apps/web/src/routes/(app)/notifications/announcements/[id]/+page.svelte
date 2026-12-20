<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArticleBody, Badge, Button, Card } from '@usehuxley/ui';
	import { audienceText, severityLabel, severityTone } from '#lib/notifications/announcements.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let a = $derived(data.announcement);
	let names = $derived(new Map(data.names));
	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
	let ended = $derived(a.expiresAt != null && new Date(a.expiresAt) <= new Date());
</script>

<PageTitle title={a.title} />

<div class="flex max-w-3xl flex-col gap-6">
	<div>
		<p class="text-sm">
			<a href={resolve('/(app)/notifications')} class="text-fg-muted hover:underline">
				Notifications
			</a>
			{#if a.canManage}
				· <a href={resolve('/(app)/notifications/sent')} class="text-fg-muted hover:underline">
					Sent
				</a>
			{/if}
		</p>
		<h1 class="mt-1 flex flex-wrap items-center gap-2 text-2xl font-semibold text-fg">
			{a.title}
			<Badge tone={severityTone(a.severity)}>{severityLabel(a.severity)}</Badge>
		</h1>
		<p class="mt-1 text-sm text-fg-muted">
			{#if a.sentByName}From {a.sentByName} ·
			{:else if a.workflowName}From the workflow {a.workflowName} ·
			{/if}{timeFormat.format(new Date(a.createdAt))}
		</p>
	</div>

	<Card>
		{#if a.body.trim()}
			<ArticleBody html={a.bodyHtml} label="Message" />
		{:else}
			<p class="text-sm text-fg-muted">No message.</p>
		{/if}
		{#if a.link}
			<p class="mt-4">
				<Button href={a.link} size="sm" rel="noopener noreferrer">Open Link</Button>
			</p>
		{/if}
	</Card>

	{#if a.canManage}
		<Card title="Delivery">
			<dl class="grid gap-3 text-sm sm:grid-cols-2">
				<div>
					<dt class="text-fg-muted">Sent To</dt>
					<dd class="text-fg">{audienceText(a.audience, names) || '—'}</dd>
				</div>
				<div>
					<dt class="text-fg-muted">Email</dt>
					<dd class="text-fg">{a.email ? 'Also emailed' : 'Not emailed'}</dd>
				</div>
				<div>
					<dt class="text-fg-muted">Staff</dt>
					<dd class="text-fg" data-testid="staff-reach">
						{a.staffRecipients} sent · {a.staffReads} read
					</dd>
				</div>
				<div>
					<dt class="text-fg-muted">Client Contacts</dt>
					<dd class="text-fg" data-testid="client-reach">
						{a.clientRecipients} sent · {a.clientReads} read
					</dd>
				</div>
				{#if a.clientRecipients > 0}
					<div>
						<dt class="text-fg-muted">Portal Banner</dt>
						<dd class="text-fg">
							{#if ended}
								Ended {timeFormat.format(new Date(a.expiresAt!))}
							{:else if a.expiresAt}
								Until {timeFormat.format(new Date(a.expiresAt))}
							{:else}
								Until each contact dismisses it
							{/if}
						</dd>
					</div>
				{/if}
			</dl>
			{#if a.clientRecipients > 0 && !ended}
				<form method="POST" action="?/expire" use:enhance class="mt-4">
					<Button type="submit" size="sm" variant="danger">End Banner Now</Button>
				</form>
			{/if}
			{#if form && 'message' in form && form.message}
				<p class="mt-2 text-sm text-danger" role="alert">{form.message}</p>
			{/if}
		</Card>
	{/if}
</div>
