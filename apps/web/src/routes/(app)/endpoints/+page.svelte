<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import {
		Button,
		FilterMenu,
		SearchBox,
		type FilterOption,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import {
		Building2,
		CircleDot,
		Laptop,
		MonitorSmartphone,
		Settings,
		ShieldAlert
	} from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import { ceilingLabel, deviceStatus, osLabel, DEVICE_STATUS } from '#lib/agents/labels.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Device = (typeof data.devices)[number];
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));

	const needsDecision = (d: Device) => d.status === 'pending' || d.status === 'quarantined';
	let waiting = $derived(data.devices.filter(needsDecision));

	let query = $state('');
	let statusFilter: string[] = $state([]);
	let osFilter: string[] = $state([]);
	let orgFilter: string[] = $state([]);

	const count = (f: (d: Device) => boolean) => data.devices.filter(f).length;
	/** "Needs a decision" (pending or quarantined), then each status. */
	const DECISION = 'decision';
	let statusOptions: FilterOption[] = $derived([
		...(waiting.length
			? [{ value: DECISION, label: 'Needs a decision', count: waiting.length }]
			: []),
		...Object.entries(DEVICE_STATUS).map(([value, s]) => ({
			value,
			label: s.label,
			count: count((d) => d.status === value)
		}))
	]);
	const statusMatches = (d: Device) =>
		!statusFilter.length ||
		statusFilter.includes(d.status) ||
		(statusFilter.includes(DECISION) && needsDecision(d));
	let osOptions: FilterOption[] = $derived(
		[...new Set(data.devices.map((d) => d.os))].sort().map((os) => ({
			value: os,
			label: osLabel(os),
			count: count((d) => d.os === os)
		}))
	);
	let orgOptions: FilterOption[] = $derived(
		[...new Set(data.devices.map((d) => d.orgId))]
			.map((id) => ({
				value: id,
				label: orgName.get(id) ?? 'Another organization',
				count: count((d) => d.orgId === id)
			}))
			.sort((a, b) => a.label.localeCompare(b.label))
	);
	let filtering = $derived(
		query.trim() !== '' || statusFilter.length > 0 || osFilter.length > 0 || orgFilter.length > 0
	);

	let shown = $derived.by(() => {
		const q = query.trim().toLowerCase();
		return data.devices.filter(
			(d) =>
				statusMatches(d) &&
				(!osFilter.length || osFilter.includes(d.os)) &&
				(!orgFilter.length || orgFilter.includes(d.orgId)) &&
				(!q ||
					[
						d.hostname,
						d.serial ?? '',
						d.osVersion ?? '',
						d.agentVersion ?? '',
						orgName.get(d.orgId) ?? ''
					]
						.join(' ')
						.toLowerCase()
						.includes(q))
		);
	});

	const view = new TableView(() => shown, {
		device: (d) => d.hostname,
		organization: (d) => orgName.get(d.orgId),
		status: (d) => deviceStatus(d.status).label,
		agent: (d) => d.agentVersion,
		canRun: (d) => ceilingLabel(d.ceiling),
		lastSeen: (d) => d.lastSeenAt
	});
</script>

<PageTitle title="Endpoints" />

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Endpoints</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Devices running the Huxley Agent. Each one reports its inventory and runs only the scripts
				its organization's signed policy and approvers allow.
			</p>
		</div>
		<div class="ml-auto">
			<Button variant="secondary" href={resolve('/(app)/settings/agents')}>
				<Settings size={15} /> Enrolment and Approvers
			</Button>
		</div>
	</div>

	{#if !data.enabled}
		<div class="rounded-card border border-border bg-surface p-10 text-center text-fg-subtle">
			<p class="font-semibold text-fg">The agent is off</p>
			<p class="mt-1 text-[13.5px]">
				Set <code>agents.enabled</code> and run the agent gateway to use it. See the
				<a class="underline" href="https://docs.usehuxley.io/agents">agent documentation</a>.
			</p>
		</div>
	{:else}
		{#if waiting.length && !statusFilter.includes(DECISION)}
			<div
				class="mb-3 flex items-center gap-2.5 rounded-card bg-warning-soft px-3.5 py-2.5 text-[13.5px] font-semibold text-warning"
				role="alert"
			>
				<ShieldAlert size={15} />
				<span>
					{waiting.length}
					{waiting.length === 1 ? 'device is' : 'devices are'} waiting for a decision.
				</span>
				<button
					type="button"
					class="ml-auto hover:underline"
					onclick={() => (statusFilter = [DECISION])}
				>
					Show
				</button>
			</div>
		{/if}

		<div class="mb-2.5 flex flex-wrap items-center gap-2">
			<SearchBox label="Search devices" bind:value={query} />
			<FilterMenu
				label="Status"
				icon={CircleDot}
				options={statusOptions}
				bind:selected={statusFilter}
			/>
			<FilterMenu label="OS" icon={Laptop} options={osOptions} bind:selected={osFilter} />
			{#if orgOptions.length > 1}
				<FilterMenu
					label="Organization"
					icon={Building2}
					options={orgOptions}
					bind:selected={orgFilter}
				/>
			{/if}
			{#if filtering}
				<button
					type="button"
					class="text-[13px] font-semibold text-accent hover:underline"
					onclick={() => {
						query = '';
						statusFilter = [];
						osFilter = [];
						orgFilter = [];
					}}
				>
					Clear Filters
				</button>
			{/if}
		</div>

		{#if !data.devices.length}
			<div
				class="flex flex-col items-center gap-2 rounded-card border border-border bg-surface p-10 text-center text-fg-subtle"
			>
				<MonitorSmartphone size={20} />
				<p class="font-semibold text-fg">No devices yet</p>
				<p class="text-[13.5px]">
					Create an enrolment token under
					<a class="text-accent hover:underline" href={resolve('/(app)/settings/agents')}>
						Settings → Huxley Agent
					</a>
					and install the agent with it.
				</p>
			</div>
		{:else if !shown.length}
			<div class="rounded-card border border-border bg-surface p-10 text-center text-fg-subtle">
				No devices match.
			</div>
		{:else}
			<Table {view} noun="devices" class="min-w-[960px]" aria-label="Devices">
				<thead>
					<tr>
						<Th sort="device">Device</Th>
						<Th sort="organization">Organization</Th>
						<Th sort="status">Status</Th>
						<Th sort="agent">Agent</Th>
						<Th sort="canRun">Can run</Th>
						<Th sort="lastSeen">Last seen</Th>
					</tr>
				</thead>
				<tbody>
					{#each view.shown as d (d.id)}
						{@const s = deviceStatus(d.status)}
						<tr class={d.status === 'revoked' ? 'opacity-60' : ''}>
							<td>
								<a data-row-link href={resolve('/(app)/endpoints/[id]', { id: d.id })}>
									{d.hostname}
								</a>
								<div class="mt-px text-[12.5px] text-fg-subtle">
									{osLabel(d.os)}{d.osVersion ? ` ${d.osVersion}` : ''}{d.arch
										? ` · ${d.arch}`
										: ''}
								</div>
							</td>
							<td class="text-[13px] whitespace-nowrap text-fg-muted">
								{orgName.get(d.orgId) ?? 'Another organization'}
							</td>
							<td class="whitespace-nowrap">
								<Chip tone={s.tone}>
									<span class="mr-1 size-[7px] rounded-full bg-current"></span>{s.label}
								</Chip>
							</td>
							<td class="font-mono text-[12.5px] whitespace-nowrap text-fg-muted">
								{d.agentVersion ?? '—'}
							</td>
							<td class="text-[13px] whitespace-nowrap text-fg-muted">
								{ceilingLabel(d.ceiling)}
							</td>
							<td class="text-[13px] whitespace-nowrap">
								{#if d.lastSeenAt}{ago(d.lastSeenAt)}{:else}<span class="text-fg-subtle">
										Never
									</span>{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</Table>
		{/if}
	{/if}
</div>
