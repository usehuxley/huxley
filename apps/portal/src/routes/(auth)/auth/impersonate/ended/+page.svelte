<script lang="ts">
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head>
	<title>Done Viewing · {data.branding.name}</title>
</svelte:head>

<main class="flex min-h-screen items-center justify-center bg-bg px-4">
	<div
		class="w-full max-w-sm rounded-card border border-border bg-surface p-6 text-center shadow-card"
	>
		<h1 class="text-xl font-semibold text-fg">You’ve Stopped Viewing as Them</h1>
		<p class="mt-3 text-sm text-fg-muted">Close this tab to go back to Huxley.</p>
	</div>
</main>
