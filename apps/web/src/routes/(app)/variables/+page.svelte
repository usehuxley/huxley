<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		Button,
		Drawer,
		Field,
		FilterMenu,
		Input,
		Select,
		toast,
		type FilterOption
	} from '@usehuxley/ui';
	import {
		ArrowDown,
		Braces,
		ChevronRight,
		CircleDot,
		Copy,
		Hash,
		KeyRound,
		Lock,
		Plus,
		Search,
		Shapes,
		Sparkles,
		ToggleLeft,
		Type,
		Workflow,
		Zap
	} from '@lucide/svelte';
	import AiModelInput from '#lib/ai/AiModelInput.svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import VersionTag from '#lib/lists/VersionTag.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import {
		KIND_LABEL,
		inTab,
		missing,
		reference,
		rows,
		short,
		text,
		where,
		type Kind,
		type Resolved,
		type Row,
		type Tab
	} from '#lib/variables/model.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let canManage = $derived(data.user.grantedPermissions.includes('variable:manage'));
	const KIND_ICON = {
		string: Type,
		number: Hash,
		bool: ToggleLeft,
		json: Braces,
		secret: KeyRound,
		ai_model: Sparkles
	};

	// The organization, those above it (for the trail) and below it.
	let byId = $derived(new Map(data.orgs.map((o) => [o.id, o])));
	let trail = $derived.by(() => {
		const out: { id: string; name: string }[] = [];
		for (let o = byId.get(data.org.parentId ?? ''); o; o = byId.get(o.parentId ?? ''))
			out.unshift(o);
		return out;
	});
	let orgs = $derived(data.overview.orgs);
	let below = $derived(orgs.slice(1));
	let orgName = (id: string) =>
		byId.get(id)?.name ?? orgs.find((o) => o.orgId === id)?.orgName ?? '';
	let hasBelow = (id: string) => orgs.some((o) => o.parentId === id);
	let orgOptions = $derived.by(() => {
		const ids = new Set(data.orgs.map((o) => o.id));
		const out: { value: string; label: string }[] = [];
		const walk = (o: (typeof data.orgs)[number], depth: number) => {
			out.push({ value: o.id, label: `${'  '.repeat(depth)}${o.name}` });
			for (const c of data.orgs.filter((x) => x.parentId === o.id)) walk(c, depth + 1);
		};
		for (const r of data.orgs.filter((o) => !o.parentId || !ids.has(o.parentId))) walk(r, 0);
		return out;
	});
	function chooseOrg(id: string) {
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page, another organization
		void goto(`?org=${id}`);
	}

	// The list.
	let all = $derived(rows(data.overview));
	let query = $state('');
	let mode = $state<'list' | 'compare'>('list');
	let top = $derived(!data.org.parentId || !byId.has(data.org.parentId));
	// The filters: where the value comes from, and the kind.
	let whereFilter: string[] = $state([]);
	let kindFilter: string[] = $state([]);
	let whereOptions: FilterOption[] = $derived(
		(
			[
				['here', 'Set here'],
				['inherited', 'Inherited'],
				['overridden', 'Overridden'],
				['missing', 'Not set']
			] as [Tab, string][]
		)
			.filter(([t]) => t !== 'inherited' || !top)
			.map(([value, label]) => ({
				value,
				label,
				count: all.filter((r) => inTab(r, value)).length
			}))
	);
	let kindOptions: FilterOption[] = $derived(
		(Object.entries(KIND_LABEL) as [Kind, string][]).map(([value, label]) => ({
			value,
			label,
			icon: KIND_ICON[value],
			count: all.filter((r) => r.kind === value).length
		}))
	);
	let filtering = $derived(query.trim() !== '' || whereFilter.length > 0 || kindFilter.length > 0);
	function clearFilters() {
		query = '';
		whereFilter = [];
		kindFilter = [];
	}
	const found = (r: Row) => {
		const q = query.trim().toLowerCase();
		return (
			!q ||
			`${r.key} ${r.description ?? ''} ${r.kind ? KIND_LABEL[r.kind] : ''}`
				.toLowerCase()
				.includes(q)
		);
	};
	let shown = $derived(
		all.filter(
			(r) =>
				found(r) &&
				(!whereFilter.length || whereFilter.some((t) => inTab(r, t as Tab))) &&
				(!kindFilter.length || (!!r.kind && kindFilter.includes(r.kind)))
		)
	);
	let missingCount = $derived(all.filter(missing).length);
	const COMPARE_MAX = 12;
	// The organization first, then those below that set their own value for
	// a variable shown (the differences Compare is for), then the rest.
	let compareOrgs = $derived.by(() => {
		const keys = new Set(shown.map((r) => r.key));
		const own = (o: (typeof orgs)[number]) => o.variables.some((v) => v.setHere && keys.has(v.key));
		return [orgs[0], ...below.filter(own), ...below.filter((o) => !own(o))].slice(0, COMPARE_MAX);
	});

	async function copy(r: Row) {
		const text = `{{ ${reference(r)} }}`;
		try {
			await navigator.clipboard.writeText(text);
			toast.push({ title: `Copied ${text}`, tone: 'success' });
		} catch {
			toast.push({ title: text });
		}
	}

	// The drawer: one variable at one organization.
	let open = $state(false);
	let openKey = $state('');
	let drawerOrg = $state('');
	let overriding = $state(false);
	let row = $derived(all.find((r) => r.key === openKey));
	let atOrg = $derived(
		orgs.find((o) => o.orgId === drawerOrg)?.variables.find((v) => v.key === openKey)
	);
	let state_ = $derived(where(atOrg));
	let editable = $derived(
		canManage && state_ !== 'locked' && (state_ !== 'inherited' || overriding)
	);
	let kind: Kind = $derived(atOrg?.type ?? row?.kind ?? 'string');
	function show(key: string, org = data.org.id) {
		openKey = key;
		drawerOrg = org;
		overriding = false;
		open = true;
	}

	const saved: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: String(result.data?.message ?? 'Saved.'), tone: 'success' });
				open = false;
				adding = false;
			} else if (result.type === 'failure') {
				toast.push({
					title: String(result.data?.message ?? 'Something went wrong.'),
					tone: 'danger'
				});
			}
		};
	};

	// Adding one.
	let adding = $state(false);
	let newKey = $state('');
	let newKind: Kind = $state('string');
	let keyOk = $derived(newKey === '' || /^[a-z][a-z0-9_]*$/.test(newKey));
	let existing = $derived(all.find((r) => r.key === newKey));

	const WORD: Record<string, string> = {
		here: 'Set here',
		override: 'Override',
		inherited: 'Inherited',
		locked: 'Locked',
		unset: 'Not set'
	};
</script>

<PageTitle title="Variables" />

{#snippet valueInput(k: Kind, current: Resolved | undefined)}
	{#if k === 'bool'}
		<Select
			id="var-value"
			name="value"
			value={current && current.value === false ? 'false' : 'true'}
			options={[
				{ value: 'true', label: 'Yes' },
				{ value: 'false', label: 'No' }
			]}
		/>
	{:else if k === 'json'}
		<textarea
			id="var-value"
			name="value"
			spellcheck="false"
			class="min-h-24 w-full rounded-control border border-border-strong bg-surface px-2.5 py-2 font-mono text-[12.5px]"
			>{current?.value !== undefined && current?.value !== null
				? JSON.stringify(current.value, null, 2)
				: ''}</textarea
		>
	{:else if k === 'ai_model'}
		<AiModelInput
			orgId={drawerOrg || data.org.id}
			name="value"
			value={current?.value}
			id="var-value"
		/>
	{:else if k === 'secret'}
		<Input
			id="var-value"
			name="value"
			type="password"
			autocomplete="new-password"
			placeholder={current?.setHere ? 'Leave blank to keep the current secret' : 'Paste the secret'}
		/>
	{:else}
		<Input
			id="var-value"
			name="value"
			type={k === 'number' ? 'number' : 'text'}
			step="any"
			value={text(current?.value)}
		/>
	{/if}
{/snippet}

{#snippet kindTag(k: Kind | null)}
	{#if k}
		{@const Icon = KIND_ICON[k]}
		<span
			class="inline-flex items-center gap-1.5 text-[12.5px] font-semibold {k === 'secret'
				? 'text-warning'
				: 'text-fg-muted'}"
		>
			<Icon size={13} />{KIND_LABEL[k]}
		</span>
	{:else}
		<span class="text-[12.5px] text-fg-subtle">Not defined</span>
	{/if}
{/snippet}

{#snippet value(r: Row)}
	{#if !r.at}
		{#if r.setBelow.length}
			<span class="text-[13px] text-fg-subtle">Varies below</span>
		{:else}
			<Chip tone={r.usedBy.length ? 'warning' : 'neutral'}>Not set</Chip>
		{/if}
	{:else if r.at.type === 'secret'}
		<span class="font-mono text-[13px] font-semibold tracking-widest text-fg-muted">••••••••</span>
		<small class="text-xs text-fg-subtle">set {ago(r.at.updatedAt)}</small>
	{:else if r.at.type === 'bool'}
		<Chip tone={r.at.value === true ? 'success' : 'neutral'}>{short(r.at)}</Chip>
	{:else}
		<code
			class="inline-block max-w-[300px] truncate rounded border border-border bg-bg px-1.5 py-0.5 align-middle font-mono text-[12.5px] text-fg"
			title={short(r.at)}
		>
			{short(r.at)}
		</code>
	{/if}
{/snippet}

{#snippet source(r: Row)}
	{@const w = where(r.at)}
	{#if w === 'here'}
		<span class="text-[13px] text-fg-muted">Set here</span>
		{#if r.at?.lockedHere}
			<span class="ml-2.5 inline-flex items-center gap-1 text-[13px] text-fg-muted">
				<Lock size={13} /> Locked below
			</span>
		{:else if r.setBelow.length}
			<button
				type="button"
				class="ml-2.5 text-[12.5px] font-semibold text-accent hover:underline"
				onclick={(e) => {
					e.stopPropagation();
					mode = 'compare';
				}}
			>
				{r.setBelow.length} Below Override
			</button>
		{/if}
	{:else if w === 'override'}
		<span title="Replaces the value set at {r.at?.overrides?.name}">
			<Chip tone="warning">Overrides {r.at?.overrides?.name}</Chip>
		</span>
	{:else if w === 'inherited'}
		<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-subtle">
			<ArrowDown size={14} /> Inherited from {r.at?.source.name}
		</span>
	{:else if w === 'locked'}
		<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-muted">
			<Lock size={14} /> Locked by {r.at?.lockedBy?.name}
		</span>
	{:else if r.setBelow.length}
		<span class="text-[13px] text-fg-subtle">
			Set below · {r.setBelow.length} of {below.length}
		</span>
	{:else}
		<span class="text-[13px] text-fg-subtle">Not set anywhere</span>
	{/if}
{/snippet}

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Variables</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Workflows read values as <code
					class="rounded bg-surface-sunken px-1 font-mono text-[12.5px] text-fg"
				>
					{'{{ vars.name }}'}
				</code>
				and secrets as
				<code class="rounded bg-surface-sunken px-1 font-mono text-[12.5px] text-fg">
					{'{{ secrets.name }}'}
				</code>. Set one at an organization and every organization below it inherits it, unless one
				sets its own. Lock it to stop that.
			</p>
		</div>
		<div class="ml-auto flex flex-wrap items-end gap-2">
			{#if data.orgs.length > 1}
				<div class="flex flex-col gap-1">
					<label for="variables-org" class="text-xs font-bold text-fg-subtle">Organization</label>
					<Select
						id="variables-org"
						class="min-w-52 font-semibold"
						options={orgOptions}
						value={data.org.id}
						onchange={(e: Event) => chooseOrg((e.currentTarget as HTMLSelectElement).value)}
					/>
				</div>
			{/if}
			{#if canManage}
				<Button
					variant="primary"
					onclick={() => {
						newKey = '';
						newKind = 'string';
						adding = true;
					}}
				>
					<Plus size={15} /> Add Variable
				</Button>
			{/if}
		</div>
	</div>

	<p class="-mt-1 mb-3.5 flex flex-wrap items-center gap-1.5 text-[13px] text-fg-subtle">
		{#if trail.length}
			{#each trail as o (o.id)}
				{o.name}<ChevronRight size={14} aria-hidden="true" />
			{/each}
			<b class="text-fg">{data.org.name}</b> · its own values and everything it inherits
		{:else if below.length}
			<ArrowDown size={14} aria-hidden="true" /> Values set here apply to the {below.length}
			{below.length === 1 ? 'organization' : 'organizations'} below
		{:else}
			Values set here apply to {data.org.name}
		{/if}
	</p>

	{#if missingCount && !(whereFilter.length === 1 && whereFilter[0] === 'missing')}
		<div
			class="mb-3 flex items-center gap-2.5 rounded-card bg-warning-soft px-3.5 py-2.5 text-[13.5px] font-semibold text-warning"
			role="alert"
		>
			<Zap size={15} />
			<span>
				{missingCount}
				{missingCount === 1 ? 'variable' : 'variables'} used by workflows {missingCount === 1
					? 'isn’t'
					: 'aren’t'} set for {data.org.name}. Runs that need {missingCount === 1 ? 'it' : 'them'}
				will fail.
			</span>
			<button
				type="button"
				class="ml-auto hover:underline"
				onclick={() => {
					clearFilters();
					whereFilter = ['missing'];
				}}
			>
				Show
			</button>
		</div>
	{/if}

	<div class="mb-2.5 flex flex-wrap items-center gap-2">
		<label
			class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search names and descriptions"
				aria-label="Search variables"
				autocomplete="off"
				bind:value={query}
			/>
		</label>
		<FilterMenu label="Where" icon={CircleDot} options={whereOptions} bind:selected={whereFilter} />
		<FilterMenu label="Type" icon={Shapes} options={kindOptions} bind:selected={kindFilter} />
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
		{#if below.length}
			<div
				class="ml-auto inline-flex overflow-hidden rounded-control border border-border-strong"
				role="group"
				aria-label="Layout"
			>
				{#each [['list', data.org.name], ['compare', 'Compare organizations']] as [value, label] (value)}
					<button
						type="button"
						class="max-w-56 truncate px-2.5 py-1 text-[12.5px] font-semibold {mode === value
							? 'bg-fg text-surface'
							: 'text-fg-subtle hover:text-fg'}"
						aria-pressed={mode === value}
						onclick={() => (mode = value as 'list' | 'compare')}
					>
						{label}
					</button>
				{/each}
			</div>
		{/if}
	</div>

	{#if !shown.length}
		<div class="rounded-card border border-border bg-surface p-10 text-center text-fg-subtle">
			{filtering ? 'No variables match these filters.' : 'No variables yet.'}
		</div>
	{:else if mode === 'compare' && below.length}
		<div class="mb-2.5 flex flex-wrap gap-4 text-[12.5px]">
			<span class="font-bold text-fg">Set here</span>
			<span class="font-bold text-warning">Override</span>
			<span class="text-fg-subtle">Inherited</span>
			<span class="inline-flex items-center gap-1 text-fg-muted"><Lock size={13} /> Locked</span>
			<span class="font-semibold text-danger">Not set, but used</span>
		</div>
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full border-collapse text-sm" aria-label="Variables by organization">
				<thead>
					<tr>
						<th
							class="border-b border-border px-2.5 py-2 text-left text-xs font-bold text-fg-subtle"
						>
							Variable
						</th>
						{#each compareOrgs as o (o.orgId)}
							<th
								class="border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap {o.orgId ===
								data.org.id
									? 'text-accent'
									: 'text-fg-subtle'}"
							>
								{o.orgName}
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each shown as r (r.key)}
						<tr class="border-b border-border last:border-b-0">
							<td class="h-[46px] px-2.5 font-mono text-[13px] font-semibold whitespace-nowrap">
								<span class="font-medium text-fg-subtle">{r.namespace}.</span>{r.key}
							</td>
							{#each compareOrgs as o (o.orgId)}
								{@const v = o.variables.find((x) => x.key === r.key)}
								{@const w = where(v)}
								<td class="px-1 whitespace-nowrap">
									<button
										type="button"
										class="flex h-[38px] w-full max-w-44 items-center gap-1 rounded px-1.5 text-left font-mono text-[12.5px] hover:bg-accent-soft {w ===
										'here'
											? 'font-bold text-fg'
											: w === 'override'
												? 'font-bold text-warning'
												: w === 'locked'
													? 'text-fg-muted'
													: 'text-fg-subtle'}"
										title="{o.orgName}: {WORD[w]}"
										onclick={() => show(r.key, o.orgId)}
									>
										{#if w === 'unset'}
											{#if r.usedBy.length}
												<span class="font-sans font-semibold text-danger">Not set</span>
											{:else}—{/if}
										{:else}
											{#if w === 'locked'}<Lock size={13} class="flex-none" />{/if}
											<span class="truncate">{short(v)}</span>
										{/if}
									</button>
								</td>
							{/each}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		{#if orgs.length > COMPARE_MAX}
			<p class="mt-2.5 text-[12.5px] text-fg-subtle">
				Showing {COMPARE_MAX} of {orgs.length} organizations: those with their own values first. Choose
				one lower in the tree to compare the organizations below it.
			</p>
		{/if}
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full min-w-[1000px] border-collapse text-sm" aria-label="Variables">
				<thead>
					<tr>
						{#each ['Variable', 'Type', `Value${top ? '' : ` for ${data.org.name}`}`, 'Where it’s set', 'Used by'] as h (h)}
							<th
								class="border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
							>
								{h}
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each shown as r (r.key)}
						<tr
							class="group cursor-pointer border-b border-border last:border-b-0 hover:bg-surface-sunken"
							onclick={() => show(r.key)}
						>
							<td class="h-[60px] px-2.5 py-1.5">
								<div class="flex items-center gap-1.5">
									<button
										type="button"
										class="font-mono text-[13px] font-semibold text-fg hover:underline"
										onclick={(e) => {
											e.stopPropagation();
											show(r.key);
										}}
									>
										<span class="font-medium text-fg-subtle">{r.namespace}.</span>{r.key}
									</button>
									<button
										type="button"
										class="grid size-6 place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 hover:bg-surface-sunken hover:text-fg focus-visible:opacity-100"
										title="Copy {`{{ ${reference(r)} }}`}"
										aria-label="Copy the reference to {r.key}"
										onclick={(e) => {
											e.stopPropagation();
											void copy(r);
										}}
									>
										<Copy size={14} />
									</button>
								</div>
								{#if r.description}
									<div class="mt-0.5 max-w-[380px] text-[12.5px] text-fg-subtle">
										{r.description}
									</div>
								{/if}
							</td>
							<td class="px-2.5 whitespace-nowrap">{@render kindTag(r.kind)}</td>
							<td class="px-2.5 whitespace-nowrap">{@render value(r)}</td>
							<td class="px-2.5 whitespace-nowrap">{@render source(r)}</td>
							<td
								class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted"
								title={r.usedBy.map((w) => w.name).join(', ')}
							>
								{#if r.usedBy.length}
									{r.usedBy.length}
									{r.usedBy.length === 1 ? 'workflow' : 'workflows'}
								{:else}
									<span class="text-fg-subtle">Unused</span>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>

<Drawer
	bind:open
	title={openKey}
	description="{row?.kind ? KIND_LABEL[row.kind] : 'Not defined'} · {orgName(drawerOrg)}"
>
	{#if row}
		<div class="flex items-center gap-2.5 rounded-control border border-border bg-bg px-2.5 py-2">
			<code class="min-w-0 flex-1 font-mono text-[13px] font-semibold break-all">
				{`{{ ${reference(row)} }}`}
			</code>
			<Button size="sm" onclick={() => copy(row)}><Copy size={14} /> Copy</Button>
		</div>

		{#if state_ === 'locked'}
			<div
				class="flex flex-col items-start gap-2 rounded-control border border-dashed border-border-strong bg-bg p-3 text-[13.5px] text-fg-muted"
			>
				<span class="flex items-center gap-1.5">
					<Lock size={14} /> Locked by {atOrg?.lockedBy?.name}, so {orgName(drawerOrg)} can’t set its
					own value.
				</span>
				<code class="rounded border border-border bg-surface px-1.5 font-mono text-[12.5px]">
					{short(atOrg)}
				</code>
			</div>
		{:else if state_ === 'inherited' && !overriding}
			<div
				class="flex flex-col items-start gap-2 rounded-control border border-dashed border-border-strong bg-bg p-3 text-[13.5px] text-fg-muted"
			>
				<span class="flex items-center gap-1.5">
					<ArrowDown size={14} /> Inherited from {atOrg?.source.name}
				</span>
				<code class="rounded border border-border bg-surface px-1.5 font-mono text-[12.5px]">
					{short(atOrg)}
				</code>
				{#if canManage}
					<Button size="sm" onclick={() => (overriding = true)}>
						Override for {orgName(drawerOrg)}
					</Button>
				{/if}
			</div>
		{:else if editable}
			<form
				id="var-form"
				method="POST"
				action="?org={data.org.id}&/variable"
				use:enhance={saved}
				class="flex flex-col gap-4"
			>
				<input type="hidden" name="orgId" value={drawerOrg} />
				<input type="hidden" name="key" value={row.key} />
				{#if row.kind}
					<input type="hidden" name="type" value={kind} />
				{:else}
					<Field label="Type" for="var-type">
						<Select
							id="var-type"
							name="type"
							bind:value={newKind}
							options={Object.entries(KIND_LABEL).map(([value, label]) => ({ value, label }))}
						/>
					</Field>
				{/if}
				<Field
					label="Value for {orgName(drawerOrg)}"
					for="var-value"
					hint={atOrg?.setHere
						? `Set ${ago(atOrg.updatedAt)}${atOrg.updatedBy ? ` by ${atOrg.updatedBy}` : ''}${kind === 'secret' ? '. Encrypted: it can be replaced but never shown.' : ''}`
						: kind === 'secret'
							? 'Stored encrypted. Once saved it can’t be shown again.'
							: undefined}
				>
					{@render valueInput(
						row.kind ? kind : newKind,
						atOrg?.setHere ? atOrg : state_ === 'inherited' ? atOrg : undefined
					)}
				</Field>
				<Field label="Description" for="var-description" hint="What it’s for">
					<Input
						id="var-description"
						name="description"
						maxlength={500}
						value={row.description ?? ''}
					/>
				</Field>
				{#if hasBelow(drawerOrg)}
					<label class="flex cursor-pointer items-start gap-2.5 text-[13.5px] font-semibold">
						<input
							type="checkbox"
							name="locked"
							class="mt-0.5 size-4 accent-accent"
							checked={!!atOrg?.lockedHere}
						/>
						<span>
							Lock below
							<small class="block text-xs font-normal text-fg-subtle">
								Organizations below use this value and can’t set their own.
							</small>
						</span>
					</label>
				{/if}
			</form>
			{#if state_ === 'override'}
				<form method="POST" action="?org={data.org.id}&/clearVariable" use:enhance={saved}>
					<input type="hidden" name="orgId" value={drawerOrg} />
					<input type="hidden" name="key" value={row.key} />
					<button type="submit" class="text-[13px] font-semibold text-accent hover:underline">
						Remove the Override and Inherit {atOrg?.overrides?.name}’s Value
					</button>
				</form>
			{/if}
		{:else}
			<p class="text-sm text-fg-muted">
				{state_ === 'unset' ? `Not set for ${orgName(drawerOrg)}.` : ''}
				{canManage ? '' : 'You can’t change variables.'}
			</p>
		{/if}

		{#if below.length}
			<p class="mt-1 text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">
				Across organizations
			</p>
			<div class="flex flex-col overflow-hidden rounded-card border border-border">
				{#each orgs as o (o.orgId)}
					{@const v = o.variables.find((x) => x.key === row.key)}
					{@const w = where(v)}
					<button
						type="button"
						class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2.5 border-t border-border px-3 py-2 text-left first:border-t-0 hover:bg-surface-sunken {o.orgId ===
						drawerOrg
							? 'bg-accent-soft'
							: ''}"
						aria-current={o.orgId === drawerOrg ? 'true' : undefined}
						onclick={() => {
							drawerOrg = o.orgId;
							overriding = false;
						}}
					>
						<b class="truncate text-[13px] font-semibold">{o.orgName}</b>
						<span
							class="inline-flex items-center gap-1 text-xs {w === 'inherited' || w === 'unset'
								? 'text-fg-subtle'
								: 'text-fg-muted'}"
						>
							{#if w === 'locked'}<Lock size={12} />{/if}{WORD[w]}
						</span>
						{#if v}
							<small class="col-span-2 truncate font-mono text-xs text-fg-subtle">{short(v)}</small>
						{/if}
					</button>
				{/each}
			</div>
		{/if}

		<p class="mt-1 text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">Used by</p>
		{#if row.usedBy.length}
			<div class="flex flex-col">
				{#each row.usedBy as w (w.id)}
					<a
						href={resolve('/(app)/workflows/[id]', { id: w.id })}
						class="flex items-center gap-2 border-t border-border py-1.5 text-[13px] first:border-t-0 hover:text-accent"
					>
						<Workflow size={14} />
						<b class="min-w-0 truncate font-semibold">{w.name}</b>
						<span class="ml-auto">
							{#if w.currentVersion}<VersionTag version={w.currentVersion} />{:else}<Chip
									tone="warning"
								>
									Draft
								</Chip>{/if}
						</span>
					</a>
				{/each}
			</div>
		{:else}
			<p class="text-[13px] text-fg-subtle">No workflows use this yet.</p>
		{/if}
	{/if}
	{#snippet footer()}
		{#if canManage && atOrg?.setHere && state_ !== 'locked'}
			<form method="POST" action="?org={data.org.id}&/clearVariable" use:enhance={saved}>
				<input type="hidden" name="orgId" value={drawerOrg} />
				<input type="hidden" name="key" value={openKey} />
				<button
					type="submit"
					class="text-[13px] font-semibold text-danger hover:underline"
					onclick={(e) => {
						if (!confirm(`Delete ${openKey} at ${orgName(drawerOrg)}?`)) e.preventDefault();
					}}
				>
					Delete{drawerOrg === data.org.id && top ? '' : ` for ${orgName(drawerOrg)}`}
				</button>
			</form>
		{/if}
		<span class="ml-auto"></span>
		<Button onclick={() => (open = false)}>{editable ? 'Cancel' : 'Close'}</Button>
		{#if editable}
			<Button variant="primary" type="submit" form="var-form">Save</Button>
		{/if}
	{/snippet}
</Drawer>

<Drawer
	bind:open={adding}
	title="Add a Variable"
	description={hasBelow(data.org.id)
		? `For ${data.org.name} and every organization below it`
		: `Just for ${data.org.name}`}
>
	<form
		id="var-new"
		method="POST"
		action="?org={data.org.id}&/variable"
		use:enhance={saved}
		class="flex flex-col gap-4"
	>
		<input type="hidden" name="orgId" value={data.org.id} />
		<Field
			label="Name"
			for="var-new-key"
			error={keyOk
				? undefined
				: 'Start with a letter, then lowercase letters, numbers and underscores'}
			hint={existing
				? `${reference(existing)} already exists. Adding it sets ${data.org.name}’s own value.`
				: 'Lowercase letters, numbers and underscores'}
		>
			<Input
				id="var-new-key"
				name="key"
				class="font-mono"
				placeholder="m365_domain"
				autocomplete="off"
				spellcheck="false"
				required
				maxlength={64}
				bind:value={newKey}
			/>
		</Field>
		<Field label="Type" for="var-new-type">
			<Select
				id="var-new-type"
				name="type"
				bind:value={newKind}
				options={Object.entries(KIND_LABEL).map(([value, label]) => ({ value, label }))}
			/>
		</Field>
		<div class="flex items-center gap-2.5 rounded-control border border-border bg-bg px-2.5 py-2">
			<span class="text-xs whitespace-nowrap text-fg-subtle">Workflows use</span>
			<code class="font-mono text-[13px] font-semibold">
				{`{{ ${newKind === 'secret' ? 'secrets' : 'vars'}.${newKey || 'name'} }}`}
			</code>
		</div>
		<Field label="Value{top ? '' : ` for ${data.org.name}`}" for="var-value">
			{@render valueInput(newKind, undefined)}
		</Field>
		<Field
			label="Description"
			for="var-new-description"
			hint="Optional, but it helps whoever builds the next workflow"
		>
			<Input
				id="var-new-description"
				name="description"
				maxlength={500}
				placeholder="What it’s for"
			/>
		</Field>
		{#if hasBelow(data.org.id)}
			<label class="flex cursor-pointer items-start gap-2.5 text-[13.5px] font-semibold">
				<input type="checkbox" name="locked" class="mt-0.5 size-4 accent-accent" />
				<span>
					Lock below
					<small class="block text-xs font-normal text-fg-subtle">
						Organizations below use this value and can’t set their own.
					</small>
				</span>
			</label>
		{/if}
	</form>
	{#snippet footer()}
		<span class="ml-auto"></span>
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button variant="primary" type="submit" form="var-new" disabled={!keyOk}>Add Variable</Button>
	{/snippet}
</Drawer>
