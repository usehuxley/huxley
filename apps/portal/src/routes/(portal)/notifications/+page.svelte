<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Bell } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import { severityLabel, severityTone } from '#lib/notifications/severity.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
</script>

<svelte:head>
	<title>Notifications · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Notifications</h1>
			<p class="mt-1 text-fg-muted">{data.notifications.unreadCount} unread</p>
		</div>
		{#if data.notifications.unreadCount > 0}
			<form method="POST" action="?/readAll" use:enhance>
				<Button type="submit" size="sm">Mark All Read</Button>
			</form>
		{/if}
	</div>

	<Card>
		{#if data.notifications.items.length === 0}
			<EmptyState title="Nothing yet" description="Announcements from your IT provider show here.">
				{#snippet icon()}<Bell size={24} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Notifications">
				{#each data.notifications.items as n (n.id)}
					<li class="flex items-start justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex flex-wrap items-center gap-2 text-sm font-medium text-fg">
								{#if !n.readAt}<span class="size-2 rounded-full bg-accent" aria-label="Unread"
									></span>{/if}
								<a
									href={resolve('/(portal)/notifications/[id]', { id: n.id })}
									class="hover:underline"
								>
									{n.title}
								</a>
								{#if n.severity !== 'info'}
									<Badge tone={severityTone(n.severity)}>{severityLabel(n.severity)}</Badge>
								{/if}
							</p>
							<p class="mt-0.5 text-xs text-fg-subtle">
								{timeFormat.format(new Date(n.createdAt))}
							</p>
						</div>
						{#if !n.readAt}
							<form method="POST" action="?/read" use:enhance>
								<input type="hidden" name="id" value={n.id} />
								<Button type="submit" size="sm" variant="ghost" aria-label="Mark “{n.title}” read">
									Mark Read
								</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
