<!--
	Says the assistant has no AI provider to answer with, and offers to set
	one up to people who may (`ai:manage`).
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { Button, Card } from '@usehuxley/ui';

	interface Props {
		/** May set up the AI provider. */
		canSetUp: boolean;
	}

	let { canSetUp }: Props = $props();
</script>

<Card title="The assistant needs an AI provider">
	<p class="text-sm text-fg">
		It uses your organization's own AI provider and key, and none is set up yet.
		{#if !canSetUp}Ask an administrator to set one up.{/if}
	</p>
	{#if canSetUp}
		<div class="mt-3">
			<Button href={resolve('/(app)/settings/ai')} size="sm">Set Up an AI Provider</Button>
		</div>
	{/if}
</Card>
