<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { KeyRound, Pencil, Plus, ShieldAlert, Trash2, Zap } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { RISK_STATUSES } from '#lib/compliance/risk.ts';
	import NodeFields from '#lib/compliance/NodeFields.svelte';
	import ReachedList from '#lib/compliance/ReachedList.svelte';
	import AccessGraph from '#lib/compliance/AccessGraph.svelte';
	import ProviderDetails from '#lib/compliance/ProviderDetails.svelte';
	import {
		EDGE_KINDS,
		NODE_KINDS,
		PRIVILEGES,
		SOURCES,
		activationText,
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
	// A Google Workspace tenant a sync made: delegation clients older than
	// the audit log can be added by hand (sc-415).
	let delegating = $state(false);
	let googleTenant = $derived(
		n.source === 'google_workspace' && n.externalId === 'tenant' && data.canManage
	);
	let others = $derived(
		d.names
			.filter((x) => x.id !== n.id)
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((x) => ({ value: x.id, label: `${x.name} (${named(NODE_KINDS, x.kind)})` }))
	);
	const privilegeOf = (e: AccessEdge) =>
		e.privilege ? ` · ${named(PRIVILEGES, e.privilege)}` : '';
	/** An eligible edge's note (sc-422, sc-429): what activating it takes,
	 * and whether it's kept from an earlier sync. */
	const eligibleOf = (e: AccessEdge) => {
		if (!e.eligible) return '';
		const parts = ['eligible', activationText(e.activation), e.stale ? 'stale' : null];
		return ` (${parts.filter(Boolean).join('; ')})`;
	};
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';

	// Edit an edge: its privilege and scopes.
	let editing: AccessEdge | null = $state(null);
	let editOpen = $state(false);
	function editEdge(e: AccessEdge) {
		editing = e;
		editOpen = true;
	}

	// Add a Risk, prefilled from the analysis (ADR-160).
	let raising = $state(false);
	let matrixId = $state('');
	let matrix = $derived(
		data.matrices.find((m) => m.id === matrixId) ??
			data.matrices.find((m) => m.isDefault) ??
			data.matrices[0]
	);
	/** The draft's 1-to-5 level on the matrix's own scale. */
	function onScale(levels: { value: number }[], level: number) {
		if (levels.length === 0) return '';
		const i = Math.round(((level - 1) / 4) * (levels.length - 1));
		return String(levels[Math.min(Math.max(i, 0), levels.length - 1)].value);
	}
	const statusLabel = (s: string) => RISK_STATUSES.find((r) => r.value === s)?.label ?? s;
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
				{#if n.status === 'disabled'}
					<Badge tone="neutral">
						{n.disabledByImport ? 'Disabled: its record is gone' : 'Disabled'}
					</Badge>
				{/if}
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			<Button href="{resolve('/(app)/compliance/access-map/simulate')}?org={n.orgId}&node={n.id}">
				<Zap size={16} /> Simulate With Others
			</Button>
			{#if googleTenant}
				<Button onclick={() => (delegating = true)}>
					<KeyRound size={16} /> Add a Delegation Client
				</Button>
			{/if}
			{#if data.canManage}
				<Button onclick={() => (raising = true)}><ShieldAlert size={16} /> Add a Risk</Button>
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
			<Card title="Risks" description="Risk register entries raised from it.">
				{#if d.risks.length === 0}
					<p class="text-sm text-fg-subtle">
						None yet.{#if data.canManage}
							Add a Risk starts one from what the map found.{/if}
					</p>
				{:else}
					<ul class="flex flex-col gap-1.5 text-sm" aria-label="Linked risks">
						{#each d.risks as r (r.id)}
							<li class="flex items-center gap-2">
								<a
									href={resolve('/(app)/compliance/risks/[id]', { id: r.id })}
									class="flex-1 font-medium text-fg hover:underline"
								>
									{r.title}
								</a>
								<span class="text-xs text-fg-subtle">{statusLabel(r.status)}</span>
								<Badge tone="neutral">{r.score}</Badge>
							</li>
						{/each}
					</ul>
				{/if}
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

	{#if n.providerDetails}
		<ProviderDetails
			details={n.providerDetails}
			today={new Date().toISOString().slice(0, 10)}
			lastSignIn={n.kind === 'identity' ? (n.lastUsedAt ?? null) : undefined}
		/>
	{/if}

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
										{named(EDGE_KINDS, e.kind).toLowerCase()}{privilegeOf(e)}{eligibleOf(e)}
									</span>
									<a
										href={resolve('/(app)/compliance/access-map/[id]', { id: other })}
										class="font-medium text-fg hover:underline"
									>
										{nameOf.get(other)}
									</a>
									<Badge tone={bandTone(e.score.band)}>{e.score.value}</Badge>
									{#if data.canManage}
										<button
											type="button"
											class="ml-auto text-fg-subtle hover:text-fg"
											aria-label="Edit the edge to {nameOf.get(other)}"
											onclick={() => editEdge(e)}
										>
											<Pencil size={14} />
										</button>
										<form method="POST" action="?/removeEdge" use:enhance={toasted()}>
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

<Dialog bind:open={editOpen} title="Edit the Edge">
	{#if editing}
		{@const e = editing}
		<form
			id="edge-edit-form"
			method="POST"
			action="?/updateEdge"
			class="grid gap-3"
			use:enhance={toasted(() => (editOpen = false))}
		>
			<input type="hidden" name="edgeId" value={e.id} />
			<input type="hidden" name="orgId" value={e.orgId} />
			<input type="hidden" name="fromNode" value={e.fromNode} />
			<input type="hidden" name="toNode" value={e.toNode} />
			<input type="hidden" name="kind" value={e.kind} />
			<input type="hidden" name="notes" value={e.notes ?? ''} />
			<p class="text-sm text-fg-muted">
				<strong>{nameOf.get(e.fromNode)}</strong>
				{named(EDGE_KINDS, e.kind).toLowerCase()}
				<strong>{nameOf.get(e.toNode)}</strong>
			</p>
			<Field
				label="Privilege"
				for="edge-edit-privilege"
				hint="For Has scope on and Runs on: Admin or Owner means control of the target."
			>
				<Select
					id="edge-edit-privilege"
					name="privilege"
					value={e.privilege ?? ''}
					options={withBlank(PRIVILEGES)}
				/>
			</Field>
			<Field label="Scopes" for="edge-edit-scopes" hint="One a line, or comma-separated.">
				<textarea id="edge-edit-scopes" name="scopes" rows="3" class={textarea}
					>{e.scopes.join('\n')}</textarea
				>
			</Field>
			<Field
				label="Used scopes"
				for="edge-edit-used"
				hint="Those it's known to use. Empty means not known; granted ones not used add to its score."
			>
				<textarea id="edge-edit-used" name="usedScopes" rows="2" class={textarea}
					>{e.usedScopes.join('\n')}</textarea
				>
			</Field>
			{#if e.imported}
				<p class="text-xs text-fg-subtle">
					An import made this edge. Once you change it, imports leave it as you set it.
				</p>
			{/if}
		</form>
	{/if}
	{#snippet footer()}
		<Button onclick={() => (editOpen = false)}>Cancel</Button>
		<Button type="submit" form="edge-edit-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={raising} title="Add a Risk">
	<form
		id="risk-form"
		method="POST"
		action="?/addRisk"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted(() => (raising = false))}
	>
		<input type="hidden" name="orgId" value={n.orgId} />
		<input type="hidden" name="vendorId" value={n.vendorId ?? ''} />
		<input type="hidden" name="assetId" value={n.assetId ?? ''} />
		<p class="text-sm text-fg-muted sm:col-span-2">
			A risk register entry linked to {n.name}, started from its score, what its compromise reaches
			and the escalation paths through it. Change anything before you add it.
		</p>
		<Field label="Risk" for="risk-title" class="sm:col-span-2">
			<Input id="risk-title" name="title" required maxlength={300} value={d.riskDraft.title} />
		</Field>
		<Field label="Description" for="risk-description" class="sm:col-span-2">
			<textarea
				id="risk-description"
				name="description"
				rows="10"
				maxlength={10000}
				class={textarea}>{d.riskDraft.description}</textarea
			>
		</Field>
		{#if data.matrices.length > 1}
			<Field label="Matrix" for="risk-matrix" class="sm:col-span-2">
				<Select
					id="risk-matrix"
					name="matrixId"
					bind:value={matrixId}
					options={data.matrices.map((m) => ({ value: m.id, label: m.name }))}
				/>
			</Field>
		{/if}
		{#if matrix}
			{#key matrix.id}
				<Field label="Likelihood" for="risk-likelihood">
					<Select
						id="risk-likelihood"
						name="likelihood"
						value={onScale(matrix.likelihood, d.riskDraft.likelihood)}
						options={matrix.likelihood.map((l) => ({
							value: String(l.value),
							label: `${l.value} · ${l.label}`
						}))}
					/>
				</Field>
				<Field label="Impact" for="risk-impact">
					<Select
						id="risk-impact"
						name="impact"
						value={onScale(matrix.impact, d.riskDraft.impact)}
						options={matrix.impact.map((l) => ({
							value: String(l.value),
							label: `${l.value} · ${l.label}`
						}))}
					/>
				</Field>
			{/key}
		{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (raising = false)}>Cancel</Button>
		<Button type="submit" form="risk-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={delegating} title="Add a Delegation Client">
	<form
		id="delegation-form"
		method="POST"
		action="?/addDelegation"
		class="grid gap-3"
		use:enhance={toasted(() => (delegating = false))}
	>
		<p class="text-sm text-fg-muted">
			The sync finds domain-wide delegation in the admin audit log, which keeps six months. Add a
			client authorized before that from the Admin console (Security → API controls → Domain-wide
			delegation). The sync keeps it until the log shows it removed.
		</p>
		<Field label="Client ID" for="dwd-client">
			<Input id="dwd-client" name="clientId" required />
		</Field>
		<Field label="Name" for="dwd-name" hint="Optional: the service account or app it's for.">
			<Input id="dwd-name" name="name" />
		</Field>
		<Field label="OAuth scopes" for="dwd-scopes" hint="One a line, or comma-separated.">
			<textarea id="dwd-scopes" name="scopes" rows="4" required class={textarea}></textarea>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (delegating = false)}>Cancel</Button>
		<Button type="submit" form="delegation-form" variant="primary">Add It</Button>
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
