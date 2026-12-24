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

<Card title="The Assistant Needs an AI Provider">
	<p class="text-sm text-fg">
		It uses the AI provider and model chosen in Settings → AI (or the workflow default), and none is
		chosen yet.
		{#if !canSetUp}Ask an administrator to set one up.{/if}
	</p>
	{#if canSetUp}
		<div class="mt-3">
			<Button href={resolve('/(app)/settings/ai')} size="sm">Set Up an AI Provider</Button>
		</div>
	{/if}
</Card>
