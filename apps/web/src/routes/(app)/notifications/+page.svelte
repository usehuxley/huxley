<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { Button, Card } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
</script>

<PageTitle title="Notifications" />

<div class="flex flex-col gap-6">
	<div class="flex items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Notifications</h1>
			<p class="mt-1 text-fg-muted">{data.feed.unreadCount} unread</p>
		</div>
		<div class="flex items-center gap-2">
			{#if data.canSend}
				<Button href={resolve('/(app)/notifications/sent')} size="sm" variant="ghost">
					Sent Notifications
				</Button>
				<Button href={resolve('/(app)/notifications/send')} size="sm">Send Notification</Button>
			{/if}
			<Button href={`${resolve('/(app)/profile')}#notifications`} size="sm" variant="ghost">
				Notification Settings
			</Button>
			{#if data.feed.unreadCount > 0}
				<form method="POST" action="?/readAll" use:enhance>
					<Button type="submit" size="sm">Mark All Read</Button>
				</form>
			{/if}
		</div>
	</div>

	<Card title="Recent">
		{#if data.feed.items.length === 0}
			<p class="text-sm text-fg-muted">Nothing yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.feed.items as n (n.id)}
					<li class="flex items-start justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex items-center gap-2 text-sm font-medium text-fg">
								{#if !n.readAt}<span class="size-2 rounded-full bg-accent" aria-label="Unread"
									></span>{/if}
								{#if n.link}
									<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- the API gives app paths -->
									<a href={n.link} class="hover:underline">{n.title}</a>
								{:else}
									{n.title}
								{/if}
							</p>
							{#if n.body}<p class="mt-0.5 text-sm text-fg-muted">{n.body}</p>{/if}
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
