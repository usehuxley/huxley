<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Plus, Trash2, Zap } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import NodeFields from '#lib/compliance/NodeFields.svelte';
	import ReachedList from '#lib/compliance/ReachedList.svelte';
	import AccessGraph from '#lib/compliance/AccessGraph.svelte';
	import {
		EDGE_KINDS,
		NODE_KINDS,
		PRIVILEGES,
		SOURCES,
		bandLabel,
		bandTone,
		impact,
		named,
		pathNames,
		withBlank,
		type AccessEdge
	} from '#lib/compliance/access.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let d = $derived(data.detail);
	let n = $derived(d.node);
	let nameOf = $derived(new Map(d.names.map((x) => [x.id, x.name])));
	let removing = $state(false);
	let linking = $state(false);
	let others = $derived(
		d.names
			.filter((x) => x.id !== n.id)
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((x) => ({ value: x.id, label: `${x.name} (${named(NODE_KINDS, x.kind)})` }))
	);
	const privilegeOf = (e: AccessEdge) =>
		e.privilege ? ` · ${named(PRIVILEGES, e.privilege)}` : '';
</script>

<PageTitle title={`${n.name} · Access Map`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<a
				href="{resolve('/(app)/compliance/access-map')}?org={n.orgId}"
				class="text-sm text-fg-muted hover:text-fg"
			>
				Access Map
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{n.name}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>{named(NODE_KINDS, n.kind)} · {SOURCES[n.source] ?? n.source}</span>
				<Badge tone={bandTone(n.score.band)}>
					Risk {bandLabel(n.score.band)} · {n.score.value}
				</Badge>
				{#if n.status === 'disabled'}<Badge tone="neutral">Disabled</Badge>{/if}
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			<Button href="{resolve('/(app)/compliance/access-map/simulate')}?org={n.orgId}&node={n.id}">
				<Zap size={16} /> Simulate With Others
			</Button>
			{#if data.canManage}
				<Button variant="danger" onclick={() => (removing = true)}>Delete</Button>
			{/if}
		</div>
	</div>

	<div class="grid gap-5 lg:grid-cols-[1fr_22rem]">
		<Card
			title="If It's Compromised"
			description="Reaches {d.simulation.reached.length} nodes and controls {d.simulation
				.controlled}. Impact {impact(d.simulation.impact)}."
		>
			{#if d.simulation.reached.length > 0}
				<AccessGraph compromised={[n.id]} reached={d.simulation.reached} names={d.names} />
				<div class="mt-3">
					<ReachedList reached={d.simulation.reached} names={d.names} />
				</div>
			{:else}
				<ReachedList reached={[]} names={d.names} />
			{/if}
		</Card>

		<div class="flex flex-col gap-5">
			<Card title="Risk Score" description="Why it scores {n.score.value} of 100.">
				{#if n.score.factors.length === 0}
					<p class="text-sm text-fg-subtle">Nothing adds to its risk.</p>
				{:else}
					<ul class="flex flex-col gap-1.5 text-sm" aria-label="Score factors">
						{#each n.score.factors as f (f.key)}
							<li class="flex gap-3">
								<span class="flex-1 text-fg">{f.label}</span>
								<span class="font-semibold text-fg-muted tabular-nums">+{f.points}</span>
							</li>
						{/each}
					</ul>
				{/if}
			</Card>
			<Card title="Hub Figures">
				<dl class="grid grid-cols-2 gap-x-4 gap-y-1 text-sm">
					<dt class="text-fg-subtle">Out-degree</dt>
					<dd class="text-right tabular-nums">{n.hub.outDegree}</dd>
					<dt class="text-fg-subtle">Weighted out-degree</dt>
					<dd class="text-right tabular-nums">{impact(n.hub.weightedOutDegree)}</dd>
					<dt class="text-fg-subtle">In-degree</dt>
					<dd class="text-right tabular-nums">{n.hub.inDegree}</dd>
					<dt class="text-fg-subtle">Blast radius</dt>
					<dd class="text-right tabular-nums">{n.hub.reached} nodes</dd>
				</dl>
			</Card>
			{#if d.escalations.length > 0}
				<Card title="Escalation Paths" description="Paths that start or pass here.">
					<ul class="flex flex-col gap-2 text-sm" aria-label="Escalation paths">
						{#each d.escalations as e, i (i)}
							<li>
								{pathNames(e.path, nameOf).join(' → ')}
								<span class="text-xs text-fg-subtle">({named(PRIVILEGES, e.toPrivilege)})</span>
							</li>
						{/each}
					</ul>
				</Card>
			{/if}
		</div>
	</div>

	<Card title="Edges" description="What it reaches, and what reaches it.">
		{#snippet actions()}
			{#if data.canManage}
				<Button size="sm" onclick={() => (linking = true)}><Plus size={14} /> Add an Edge</Button>
			{/if}
		{/snippet}
		<div class="grid gap-5 md:grid-cols-2">
			{#each [{ title: 'Outgoing', list: d.outgoing, out: true }, { title: 'Incoming', list: d.incoming, out: false }] as side (side.title)}
				<div>
					<h3 class="mb-2 text-xs font-semibold tracking-wide text-fg-muted uppercase">
						{side.title}
					</h3>
					{#if side.list.length === 0}
						<p class="text-sm text-fg-subtle">None.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="{side.title} edges">
							{#each side.list as e (e.id)}
								{@const other = side.out ? e.toNode : e.fromNode}
								<li class="flex items-center gap-2 py-2 text-sm">
									<span class="text-fg-subtle">
										{side.out ? '' : 'from'}
										{named(EDGE_KINDS, e.kind).toLowerCase()}{privilegeOf(e)}
									</span>
									<a
										href={resolve('/(app)/compliance/access-map/[id]', { id: other })}
										class="font-medium text-fg hover:underline"
									>
										{nameOf.get(other)}
									</a>
									<Badge tone={bandTone(e.score.band)}>{e.score.value}</Badge>
									{#if data.canManage}
										<form
											method="POST"
											action="?/removeEdge"
											class="ml-auto"
											use:enhance={toasted()}
										>
											<input type="hidden" name="edgeId" value={e.id} />
											<button
												type="submit"
												class="text-fg-subtle hover:text-danger"
												aria-label="Remove the edge to {nameOf.get(other)}"
											>
												<Trash2 size={14} />
											</button>
										</form>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			{/each}
		</div>
	</Card>

	<Card title="Attributes" description="What the score and the analysis use.">
		<form method="POST" action="?/save" class="grid gap-3 sm:grid-cols-2" use:enhance={toasted()}>
			<input type="hidden" name="orgId" value={n.orgId} />
			<fieldset class="contents" disabled={!data.canManage}>
				<NodeFields node={n} me={data.me} vendors={data.vendors} prefix="edit" />
			</fieldset>
			{#if data.canManage}
				<div class="sm:col-span-2">
					<Button type="submit" variant="primary">Save</Button>
				</div>
			{/if}
		</form>
	</Card>
</div>

<Dialog bind:open={linking} title="Add an Edge">
	<form
		id="edge-form"
		method="POST"
		action="?/addEdge"
		class="grid gap-3"
		use:enhance={toasted(() => (linking = false))}
	>
		<input type="hidden" name="orgId" value={n.orgId} />
		<input type="hidden" name="fromNode" value={n.id} />
		<p class="text-sm text-fg-muted">From <strong>{n.name}</strong></p>
		<Field label="How" for="edge-kind">
			<Select id="edge-kind" name="kind" options={EDGE_KINDS} />
		</Field>
		<Field label="To" for="edge-to">
			<Select id="edge-to" name="toNode" options={others} />
		</Field>
		<Field
			label="Privilege"
			for="edge-privilege"
			hint="For Has scope on and Runs on: Admin or Owner means control of the target."
		>
			<Select id="edge-privilege" name="privilege" options={withBlank(PRIVILEGES)} />
		</Field>
		<Field label="Scopes" for="edge-scopes" hint="Optional, comma-separated.">
			<Input id="edge-scopes" name="scopes" />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (linking = false)}>Cancel</Button>
		<Button type="submit" form="edge-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={removing} title="Delete This Node?">
	<p class="text-sm text-fg-muted">
		{n.name} and its edges leave the map.{#if n.source !== 'manual'}
			It was imported, so the next import adds it again: set its status to Disabled to keep it out
			of the analysis instead.{/if}
	</p>
	{#snippet footer()}
		<Button onclick={() => (removing = false)}>Cancel</Button>
		<form method="POST" action="?/delete" use:enhance={toasted()}>
			<input type="hidden" name="orgId" value={n.orgId} />
			<Button type="submit" variant="danger">Delete It</Button>
		</form>
	{/snippet}
</Dialog>
