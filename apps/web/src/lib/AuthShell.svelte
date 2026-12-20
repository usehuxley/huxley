<script lang="ts">
	import type { Snippet } from 'svelte';
	import { GridBackdrop } from '@usehuxley/ui';
	import PageTitle from '#lib/PageTitle.svelte';
	import SignInMark from '#lib/SignInMark.svelte';

	let { title, children }: { title: string; children: Snippet } = $props();
</script>

<PageTitle {title} />

<main
	class="relative isolate flex min-h-screen items-center justify-center overflow-hidden bg-bg px-4"
>
	<GridBackdrop />
	<div class="w-full max-w-sm">
		<div class="mb-8 flex flex-col items-center gap-3 text-center">
			<SignInMark />
			<h1 class="text-xl font-semibold text-fg">{title}</h1>
		</div>
		<div class="rounded-card border border-border bg-surface p-6 shadow-card">
			{@render children()}
		</div>
	</div>
</main>
