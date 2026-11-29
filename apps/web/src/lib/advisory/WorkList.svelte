<!-- A titled list of things to do, each linking where to do it. -->
<script lang="ts">
	import { Card } from '@usehuxley/ui';

	let {
		title,
		description = '',
		items,
		empty = 'Nothing here.'
	}: {
		title: string;
		description?: string;
		items: { orgName: string; title: string; on?: string | null; link: string }[];
		empty?: string;
	} = $props();
</script>

<Card {title} {description}>
	{#if items.length === 0}
		<p class="text-sm text-fg-muted">{empty}</p>
	{:else}
		<ul class="divide-y divide-border text-sm" aria-label={title}>
			{#each items as i, k (k)}
				<li class="flex items-center gap-2 py-1.5">
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- the API gives app paths -->
					<a href={i.link} class="min-w-0 flex-1 truncate text-fg hover:underline">{i.title}</a>
					<span class="shrink-0 text-xs text-fg-subtle">
						{i.orgName}{#if i.on}
							· {i.on}{/if}
					</span>
				</li>
			{/each}
		</ul>
	{/if}
</Card>
