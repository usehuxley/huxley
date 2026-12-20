<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { Badge, Card } from '@usehuxley/ui';
	import { statusBadge } from '#lib/status.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let badge = $derived(statusBadge(data.status));
</script>

<PageTitle title="Platform Status · Settings" />

<Card title="Platform Status" description="Whether the API and its database are up.">
	{#snippet actions()}
		<Badge tone={badge.tone}>{badge.label}</Badge>
	{/snippet}
	<p class="text-sm text-fg-muted">
		{#if data.status.state === 'ready'}
			API version {data.status.version} is ready.
		{:else if data.status.state === 'degraded'}
			{data.status.detail}
		{:else}
			The web app could not reach the API. Check that the server is running and
			<code class="font-mono text-fg">HUXLEY_API_URL</code> points at it.
		{/if}
	</p>
</Card>
