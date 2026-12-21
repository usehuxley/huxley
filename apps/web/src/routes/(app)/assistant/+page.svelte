<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import Chat from '#lib/assistant/Chat.svelte';
	import NoProvider from '#lib/assistant/NoProvider.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let conversation = $derived(data.conversation);
	let canSetUp = $derived(data.user.grantedPermissions.includes('ai:manage'));
	// Opened, but it drew on access the person no longer has: it can only go.
	let lockedOpen = $derived(
		data.conversations.find((c) => c.locked && c.id === page.url.searchParams.get('c')) ?? null
	);
</script>

<PageTitle title="Assistant" />

<div class="flex flex-col gap-6 lg:flex-row">
	<aside class="flex shrink-0 flex-col gap-2 lg:w-64">
		<a href={resolve('/(app)/assistant')} class="text-sm font-medium hover:underline">
			New Conversation
		</a>
		<ul class="flex flex-col gap-1 text-sm" aria-label="Conversations">
			{#each data.conversations as c (c.id)}
				<li>
					<!-- eslint-disable svelte/no-navigation-without-resolve -- resolve() plus a query string -->
					<a
						href={`${resolve('/(app)/assistant')}?c=${c.id}`}
						class="block truncate rounded-control px-2 py-1 hover:bg-surface-sunken {conversation?.id ===
						c.id
							? 'bg-surface-sunken font-medium'
							: ''}"
					>
						{c.title}
						{#if c.locked}<span class="text-xs text-fg-subtle">· locked</span>{/if}
					</a>
					<!-- eslint-enable svelte/no-navigation-without-resolve -->
				</li>
			{/each}
		</ul>
	</aside>

	<div class="flex min-w-0 flex-1 flex-col gap-4">
		<header>
			<h1 class="text-2xl font-semibold text-fg">Assistant</h1>
			<p class="mt-1 text-sm text-fg-muted">
				Build and debug workflows, or ask about your setup. It acts with your permissions, saves
				only drafts, and asks before changing anything.
			</p>
		</header>
		{#if !data.provider}
			<NoProvider {canSetUp} />
		{/if}
		{#if data.provider || conversation || lockedOpen}
			<Chat
				{conversation}
				locked={lockedOpen}
				orgId={data.orgId}
				context={data.context}
				showContext
				error={form && 'message' in form ? (form.message ?? null) : null}
				opened={(id) => `${resolve('/(app)/assistant')}?c=${id}`}
			/>
		{/if}
	</div>
</div>
