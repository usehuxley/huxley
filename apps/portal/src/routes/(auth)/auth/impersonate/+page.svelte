<script lang="ts">
	import { Button } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>View as a Contact · {data.branding.name}</title>
</svelte:head>

<main class="flex min-h-screen items-center justify-center bg-bg px-4">
	<div
		class="w-full max-w-sm rounded-card border border-border bg-surface p-6 text-center shadow-card"
	>
		<h1 class="text-xl font-semibold text-fg">View the Portal as a Contact</h1>
		{#if data.token}
			<p class="mt-3 text-sm text-fg-muted">
				You’ll see {data.branding.name} as they do, read-only. It’s recorded in the audit log.
			</p>
			<form method="POST" class="mt-5">
				<input type="hidden" name="token" value={data.token} />
				<Button type="submit" variant="primary" block>Open the Portal</Button>
			</form>
		{:else}
			<p class="mt-3 text-sm text-fg-muted">This link is incomplete. Start again from Huxley.</p>
		{/if}
		{#if form?.message}<p class="mt-3 text-sm text-danger" role="alert">{form.message}</p>{/if}
	</div>
</main>
