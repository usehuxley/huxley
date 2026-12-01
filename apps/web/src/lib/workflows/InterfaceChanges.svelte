<!--
	Changes to a workflow's inputs and outputs (from /impact, or a published
	version), breaking ones marked. Names in `backticks` show as code.
-->
<script lang="ts">
	import type { components } from '@usehuxley/api-client';
	import { Badge } from '@usehuxley/ui';

	let {
		changes,
		label = 'Interface changes'
	}: { changes: components['schemas']['Change'][]; label?: string } = $props();
</script>

<ul class="flex flex-col gap-1" aria-label={label}>
	{#each changes as change (change.kind + change.name)}
		<li class="flex flex-wrap items-center gap-2 text-sm text-fg-muted">
			<span>
				{#each change.message.split('`') as part, i (i)}{#if i % 2}<code class="text-fg">
							{part}
						</code>{:else}{part}{/if}{/each}
			</span>
			{#if change.breaking}<Badge tone="danger">Breaking</Badge>{/if}
		</li>
	{/each}
</ul>
