<!--
	The service tickets related to a project (sc-245): support tickets
	about it, not its tasks. Set from the ticket's Project section.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Card } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { categoryTone, priorityOf } from '#lib/tickets/labels.ts';

	let { tickets }: { tickets: components['schemas']['Ticket'][] } = $props();
</script>

<Card title="Related Tickets">
	{#if tickets.length === 0}
		<p class="text-sm text-fg-muted">
			None. Relate a ticket to this project from the ticket’s Project section.
		</p>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Related tickets">
			{#each tickets as t (t.id)}
				{@const priority = priorityOf(t.priority)}
				<li class="flex flex-wrap items-center justify-between gap-2 py-1.5 text-sm">
					<a
						href={resolve('/(app)/tickets/[id]', { id: t.id })}
						class="min-w-0 truncate text-accent hover:underline"
					>
						{t.reference} · {t.title}
					</a>
					<span class="flex flex-wrap items-center gap-2 text-fg-muted">
						<span>{t.assigneeUserName ?? t.assigneeTeamName ?? 'Unassigned'}</span>
						<Badge tone={priority.tone}>{priority.short}</Badge>
						<Badge tone={categoryTone(t.statusCategory)}>{t.statusName}</Badge>
					</span>
				</li>
			{/each}
		</ul>
	{/if}
</Card>
