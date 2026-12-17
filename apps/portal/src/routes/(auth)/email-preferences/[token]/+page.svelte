<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let link = $derived(data.link);
	let subscribed = $derived(form && 'email' in form ? form.email : link.preference.email);
	let label = $derived(link.preference.label.toLowerCase());
</script>

<svelte:head>
	<title>Email Settings · {link.branding.name}</title>
	<meta name="robots" content="noindex" />
</svelte:head>

<main class="flex min-h-screen items-center justify-center bg-bg px-4">
	<div class="w-full max-w-lg rounded-card border border-border bg-surface p-6 shadow-card">
		<h1 class="text-xl font-semibold text-fg">Email Settings</h1>
		<p class="mt-1 text-sm text-fg-muted">From {link.company}, to {link.maskedEmail}</p>
		<h2 class="mt-4 font-medium text-fg">{link.preference.label}</h2>
		<p class="mt-1 text-sm text-fg-muted">{link.preference.description}</p>
		{#if subscribed}
			<p class="mt-4 text-fg" role="status">We email you {label}.</p>
			<form method="POST" action="?/unsubscribe" class="mt-4" use:enhance>
				<Button type="submit">Unsubscribe</Button>
			</form>
		{:else}
			<p class="mt-4 text-fg" role="status">
				You’re unsubscribed: we won’t email you {label}. They still show in the portal.
			</p>
			{#if link.preference.alwaysSent}
				<p class="mt-1 text-sm text-fg-subtle">{link.preference.alwaysSent}</p>
			{/if}
			<form method="POST" action="?/resubscribe" class="mt-4" use:enhance>
				<Button type="submit" variant="secondary">Resubscribe</Button>
			</form>
		{/if}
		{#if form && 'message' in form}<p class="mt-3 text-sm text-danger" role="alert">
				{form.message}
			</p>{/if}
		<p class="mt-6 text-sm">
			<a href={resolve('/(portal)/profile/notifications')} class="text-accent hover:underline">
				Sign In to Manage All Your Email Settings
			</a>
		</p>
	</div>
</main>
