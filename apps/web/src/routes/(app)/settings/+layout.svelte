<!-- Settings: its sections are the Settings menu beside the rail (routes/(app)/+layout.svelte). -->
<script lang="ts">
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();
</script>

<div class="mx-auto flex max-w-6xl flex-col gap-6">
	<h1 class="text-2xl font-semibold text-fg">Settings</h1>
	{@render children()}
</div>
