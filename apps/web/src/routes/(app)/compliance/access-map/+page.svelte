<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, DownloadCloud, Plus, Scale, Shapes, Spline, Zap } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select,
		Tabs
	} from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { refilter } from '#lib/lists/query.ts';
	import NodeFields from '#lib/compliance/NodeFields.svelte';
	import AccessGraph from '#lib/compliance/AccessGraph.svelte';
	import {
		AUTH_MECHANISMS,
		EDGE_KINDS,
		GRAPH_LIMIT,
		NODE_KINDS,
		PRIVILEGES,
		STORAGES,
		TENANCIES,
		bandLabel,
		bandTone,
		impact,
		named,
		pathNames,
		withBlank
	} from '#lib/compliance/access.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let m = $derived(data.map);
	let names = $derived(new Map(m.nodes.map((n) => [n.id, n.name])));
	let adding = $state(false);
	let linking = $state(false);
	let tab = $state('nodes');
	let query = $state('');
	let kinds: string[] = $state([]);
	let shown = $derived(
		m.nodes.filter(
			(n) =>
				(kinds.length === 0 || kinds.includes(n.kind)) &&
				(!query.trim() || n.name.toLowerCase().includes(query.trim().toLowerCase()))
		)
	);
	let nodeOptions = $derived(
		[...m.nodes]
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((n) => ({ value: n.id, label: `${n.name} (${named(NODE_KINDS, n.kind)})` }))
	);
</script>

<PageTitle title="Access Map" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Access Map</h1>
			<p class="mt-1 max-w-3xl text-sm text-fg-subtle">
				The SaaS connections, apps, identities and agents {data.orgName} depends on, what each can reach,
				and what a compromise of one would take with it.
			</p>
		</div>
		<div class="ml-auto flex flex-wrap gap-2">
			<Button href={resolve('/(app)/compliance/access-map/scoring')}>
				<Scale size={16} /> Scoring
			</Button>
			{#if m.nodes.length > 0}
				<Button href="{resolve('/(app)/compliance/access-map/simulate')}?org={data.orgId}">
					<Zap size={16} /> Simulate a Compromise
				</Button>
			{/if}
			{#if data.canManage}
				<form method="POST" action="?/import" use:enhance={toasted()}>
					<input type="hidden" name="orgId" value={data.orgId} />
					<Button type="submit"><DownloadCloud size={16} /> Import From Huxley</Button>
				</form>
				<Button onclick={() => (linking = true)} disabled={m.nodes.length < 2}>
					<Spline size={16} /> Add an Edge
				</Button>
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Add a Node
				</Button>
			{/if}
		</div>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		{#if data.orgs.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				single
				options={data.orgs}
				selected={[data.orgId]}
				onchange={(selected: string[]) => refilter({ org: selected[0] })}
			/>
		{/if}
		<SearchBox label="Search nodes" placeholder="Search names" class="w-64" bind:value={query} />
		<FilterMenu
			label="Kind"
			icon={Shapes}
			options={NODE_KINDS}
			selected={kinds}
			onchange={(selected: string[]) => (kinds = selected)}
		/>
		<p class="ml-auto text-sm text-fg-subtle" aria-label="Summary">
			{m.summary.nodes} nodes · {m.summary.edges} edges ·
			<span class="font-semibold text-danger">{m.summary.critical} critical</span> ·
			{m.summary.high} high · {m.summary.escalations} escalation paths
		</p>
	</div>

	{#if m.nodes.length === 0}
		<Card>
			<EmptyState
				title="Nothing mapped yet"
				description={data.canManage
					? 'Import From Huxley adds the connections, agents and vendors Huxley knows about, and the enterprise apps, OAuth grants, admin roles and privileged users of its Entra ID and Google Workspace connections. Add data stores by hand.'
					: 'Nobody has mapped this organization yet.'}
			/>
		</Card>
	{:else}
		<Tabs
			bind:value={tab}
			label="Access map sections"
			items={[
				{ value: 'nodes', label: `Nodes (${m.nodes.length})` },
				{ value: 'graph', label: 'Graph' },
				{ value: 'hubs', label: `Hubs (${m.hubs.length})` },
				{ value: 'paths', label: `Escalation Paths (${m.escalations.length})` }
			]}
		>
			{#snippet panel(value)}
				{#if value === 'nodes'}
					<div class="overflow-x-auto rounded-card border border-border bg-surface">
						<table class="w-full text-left text-sm" aria-label="Nodes">
							<thead
								class="border-b border-border bg-surface-sunken text-xs tracking-wide text-fg-muted uppercase"
							>
								<tr>
									<th class="px-4 py-2.5 font-medium">Node</th>
									<th class="px-4 py-2.5 font-medium">Auth</th>
									<th class="px-4 py-2.5 font-medium">Privilege</th>
									<th class="px-4 py-2.5 font-medium">Tenancy</th>
									<th class="px-4 py-2.5 font-medium">Credential</th>
									<th class="px-4 py-2.5 text-right font-medium">Out</th>
									<th class="px-4 py-2.5 text-right font-medium">Reaches</th>
									<th class="px-4 py-2.5 text-right font-medium">Score</th>
								</tr>
							</thead>
							<tbody class="divide-y divide-border">
								{#each shown as n (n.id)}
									<tr class={n.status === 'disabled' ? 'opacity-60' : ''}>
										<td class="px-4 py-2.5">
											<a
												href={resolve('/(app)/compliance/access-map/[id]', { id: n.id })}
												class="font-medium text-fg hover:underline"
											>
												{n.name}
											</a>
											<p class="text-xs text-fg-subtle">
												{named(NODE_KINDS, n.kind)}{#if n.status === 'disabled'}
													· Disabled{/if}
											</p>
										</td>
										<td class="px-4 py-2.5 text-fg-muted">
											{named(AUTH_MECHANISMS, n.authMechanism)}
										</td>
										<td class="px-4 py-2.5 text-fg-muted">{named(PRIVILEGES, n.privilege)}</td>
										<td class="px-4 py-2.5 text-fg-muted">{named(TENANCIES, n.tenancy)}</td>
										<td class="px-4 py-2.5 text-fg-muted">
											{named(STORAGES, n.credentialStorage)}
										</td>
										<td class="px-4 py-2.5 text-right tabular-nums">{n.hub.outDegree}</td>
										<td class="px-4 py-2.5 text-right tabular-nums">
											{n.hub.reached}{#if n.hub.controlled}
												<span class="text-fg-subtle">({n.hub.controlled} controlled)</span>{/if}
										</td>
										<td class="px-4 py-2.5 text-right">
											<Badge tone={bandTone(n.score.band)}>
												{bandLabel(n.score.band)} · {n.score.value}
											</Badge>
										</td>
									</tr>
								{:else}
									<tr>
										<td colspan="8" class="px-4 py-6 text-center text-fg-subtle">
											No nodes match.
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{:else if value === 'graph'}
					<Card
						title="Whole Map"
						description={shown.length > GRAPH_LIMIT
							? `The ${GRAPH_LIMIT} highest-scoring of ${shown.length} nodes. Filter by kind or search to see others.`
							: 'Each node in the column of its distance from one nothing reaches, its border showing its score.'}
					>
						{#if shown.length === 0}
							<EmptyState title="No nodes match" description="Change the filters." />
						{:else}
							<AccessGraph map={{ nodes: shown, edges: m.edges }} tall />
						{/if}
					</Card>
				{:else if value === 'hubs'}
					<Card
						title="Hub Ranking"
						description="Out-degree analysis: the nodes whose compromise reaches the most, weighted by what they reach. Reduce or split these first."
					>
						{#if m.hubs.length === 0}
							<EmptyState title="No hubs" description="No node reaches another yet. Add edges." />
						{:else}
							<table class="w-full text-left text-sm" aria-label="Hubs">
								<thead class="text-xs tracking-wide text-fg-muted uppercase">
									<tr>
										<th class="py-2 font-medium">#</th>
										<th class="py-2 font-medium">Node</th>
										<th class="py-2 text-right font-medium">Out-Degree</th>
										<th class="py-2 text-right font-medium">Weighted</th>
										<th class="py-2 text-right font-medium">In-Degree</th>
										<th class="py-2 text-right font-medium">Reaches</th>
										<th class="py-2 text-right font-medium">Controls</th>
										<th class="py-2 text-right font-medium">Impact</th>
									</tr>
								</thead>
								<tbody class="divide-y divide-border">
									{#each m.hubs as h, i (h.nodeId)}
										<tr>
											<td class="py-2 text-fg-subtle tabular-nums">{i + 1}</td>
											<td class="py-2">
												<a
													href={resolve('/(app)/compliance/access-map/[id]', { id: h.nodeId })}
													class="font-medium text-fg hover:underline"
												>
													{names.get(h.nodeId)}
												</a>
											</td>
											<td class="py-2 text-right tabular-nums">{h.outDegree}</td>
											<td class="py-2 text-right tabular-nums">{impact(h.weightedOutDegree)}</td>
											<td class="py-2 text-right tabular-nums">{h.inDegree}</td>
											<td class="py-2 text-right tabular-nums">{h.reached}</td>
											<td class="py-2 text-right tabular-nums">{h.controlled}</td>
											<td class="py-2 text-right font-semibold tabular-nums">{impact(h.impact)}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						{/if}
					</Card>
				{:else}
					<Card
						title="Privilege Escalation Paths"
						description="Ways from a node with little or no privilege to control of an admin or owner, most privilege gained first."
					>
						{#if m.escalations.length === 0}
							<EmptyState
								title="No escalation paths"
								description="No low-privilege node reaches control of an admin or owner."
							/>
						{:else}
							<ul class="divide-y divide-border" aria-label="Escalation paths">
								{#each m.escalations as e, i (i)}
									<li class="flex flex-col gap-1.5 py-3">
										<div class="flex flex-wrap items-center gap-2 text-sm">
											<Badge tone="neutral">
												{named(PRIVILEGES, e.fromPrivilege) === '—'
													? 'No privilege'
													: named(PRIVILEGES, e.fromPrivilege)}
											</Badge>
											<span class="text-fg-subtle">to</span>
											<Badge tone="danger">{named(PRIVILEGES, e.toPrivilege)}</Badge>
											<span class="text-xs text-fg-subtle">
												{e.path.length} steps · effort {e.cost}
											</span>
										</div>
										<p class="flex flex-wrap items-center gap-1 text-sm">
											{#each pathNames(e.path, names) as name, j (j)}
												{#if j > 0}
													<span
														class="text-fg-subtle"
														title={named(EDGE_KINDS, e.path[j - 1].kind)}
													>
														→
													</span>
												{/if}
												<span class="rounded-control bg-surface-sunken px-1.5 py-0.5 font-medium">
													{name}
												</span>
											{/each}
										</p>
									</li>
								{/each}
							</ul>
						{/if}
					</Card>
				{/if}
			{/snippet}
		</Tabs>
	{/if}
</div>

<Dialog bind:open={adding} title="Add a Node">
	<form
		id="node-form"
		method="POST"
		action="?/createNode"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		<input type="hidden" name="orgId" value={data.orgId} />
		<NodeFields me={data.me} full={false} />
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="node-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={linking} title="Add an Edge">
	<form
		id="edge-form"
		method="POST"
		action="?/createEdge"
		class="grid gap-3"
		use:enhance={toasted(() => (linking = false))}
	>
		<input type="hidden" name="orgId" value={data.orgId} />
		<Field label="From" for="edge-from">
			<Select id="edge-from" name="fromNode" options={nodeOptions} />
		</Field>
		<Field label="How" for="edge-kind">
			<Select id="edge-kind" name="kind" options={EDGE_KINDS} />
		</Field>
		<Field label="To" for="edge-to">
			<Select id="edge-to" name="toNode" options={nodeOptions} />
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
