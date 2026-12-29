<script lang="ts">
	// What a simulated compromise reaches, with the cheapest path to each.
	import { resolve } from '$app/paths';
	import { Badge, EmptyState } from '@usehuxley/ui';
	import {
		EDGE_KINDS,
		GAINED,
		NODE_KINDS,
		gainedTone,
		named,
		pathNames,
		type NodeName,
		type PathStep
	} from './access.ts';

	type Reached = { nodeId: string; gained: string; depth: number; cost: number; path: PathStep[] };
	let { reached, names }: { reached: Reached[]; names: NodeName[] } = $props();
	let byId = $derived(new Map(names.map((n) => [n.id, n])));
	let nameOf = $derived(new Map(names.map((n) => [n.id, n.name])));
</script>

{#if reached.length === 0}
	<EmptyState title="Nothing else is reached" description="No edge leads anywhere from here." />
{:else}
	<ul class="divide-y divide-border" aria-label="Reached nodes">
		{#each reached as r (r.nodeId)}
			{@const n = byId.get(r.nodeId)}
			<li class="flex flex-col gap-1 py-2.5">
				<div class="flex flex-wrap items-center gap-2">
					<a
						href={resolve('/(app)/compliance/access-map/[id]', { id: r.nodeId })}
						class="text-sm font-medium text-fg hover:underline"
					>
						{n?.name ?? 'Unknown'}
					</a>
					<span class="text-xs text-fg-subtle">{named(NODE_KINDS, n?.kind)}</span>
					<Badge tone={gainedTone(r.gained)}>{GAINED[r.gained] ?? r.gained}</Badge>
					<span class="ml-auto text-xs text-fg-subtle">
						{r.depth} step{r.depth === 1 ? '' : 's'} · effort {r.cost}
					</span>
				</div>
				<p class="flex flex-wrap items-center gap-1 text-xs text-fg-muted">
					{#each pathNames(r.path, nameOf) as name, j (j)}
						{#if j > 0}
							{@const s = r.path[j - 1]}
							<span class="text-fg-subtle">
								→ {s.reverse ? 'hosts' : named(EDGE_KINDS, s.kind).toLowerCase()} →
							</span>
						{/if}
						<span>{name}</span>
					{/each}
				</p>
			</li>
		{/each}
	</ul>
{/if}
