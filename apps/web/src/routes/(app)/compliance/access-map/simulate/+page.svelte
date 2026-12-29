<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Zap } from '@lucide/svelte';
	import { Button, Card, EmptyState, SearchBox } from '@usehuxley/ui';
	import AccessGraph from '#lib/compliance/AccessGraph.svelte';
	import ReachedList from '#lib/compliance/ReachedList.svelte';
	import { NODE_KINDS, impact, named } from '#lib/compliance/access.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let query = $state('');
	let shown = $derived(
		data.nodes.filter(
			(n) =>
				data.chosen.includes(n.id) ||
				!query.trim() ||
				n.name.toLowerCase().includes(query.trim().toLowerCase())
		)
	);
	let r = $derived(data.result);
</script>

<PageTitle title="Simulate a Compromise · Access Map" />

<div class="flex flex-col gap-5">
	<div>
		<a
			href="{resolve('/(app)/compliance/access-map')}?org={data.orgId}"
			class="text-sm text-fg-muted hover:text-fg"
		>
			Access Map
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Simulate a Compromise
		</h1>
		<p class="mt-1 max-w-3xl text-sm text-fg-subtle">
			Choose what an attacker has, in {data.orgName}: everything those nodes can act as, hold
			credentials for or administer is taken too. Nothing is changed.
		</p>
	</div>

	<div class="grid gap-5 lg:grid-cols-[20rem_1fr]">
		<Card title="Compromised">
			<form method="GET" class="flex flex-col gap-3" data-sveltekit-keepfocus>
				<input type="hidden" name="org" value={data.orgId} />
				<SearchBox label="Search nodes" placeholder="Search names" bind:value={query} />
				<ul class="flex max-h-[28rem] flex-col gap-1 overflow-y-auto text-sm" aria-label="Nodes">
					{#each shown as n (n.id)}
						<li>
							<label class="flex items-center gap-2">
								<input
									type="checkbox"
									name="node"
									value={n.id}
									checked={data.chosen.includes(n.id)}
								/>
								<span class="min-w-0 flex-1 truncate">{n.name}</span>
								<span class="text-xs text-fg-subtle">{named(NODE_KINDS, n.kind)}</span>
							</label>
						</li>
					{:else}
						<li class="text-fg-subtle">No nodes match.</li>
					{/each}
				</ul>
				<Button type="submit" variant="primary"><Zap size={16} /> Simulate</Button>
			</form>
		</Card>

		<Card
			title="What It Reaches"
			description={r
				? `${r.controlled} controlled, ${r.exposed} with read or write access. Impact ${impact(r.impact)}.`
				: undefined}
		>
			{#if !r}
				<EmptyState
					title="Choose what's compromised"
					description="Tick one or more nodes and click Simulate."
				/>
			{:else}
				{#if r.reached.length > 0}
					<AccessGraph compromised={r.compromised} reached={r.reached} names={r.names} />
				{/if}
				<div class="mt-3">
					<ReachedList reached={r.reached} names={r.names} />
				</div>
			{/if}
		</Card>
	</div>
</div>
