<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Button, FilterMenu, type FilterOption } from '@usehuxley/ui';
	import {
		Building2,
		CircleDot,
		Laptop,
		MonitorSmartphone,
		Search,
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

	let tab = $state<'all' | 'waiting'>('all');
	let query = $state('');
	let statusFilter: string[] = $state([]);
	let osFilter: string[] = $state([]);
	let orgFilter: string[] = $state([]);

	const count = (f: (d: Device) => boolean) => data.devices.filter(f).length;
	let statusOptions: FilterOption[] = $derived(
		Object.entries(DEVICE_STATUS).map(([value, s]) => ({
			value,
			label: s.label,
			count: count((d) => d.status === value)
		}))
	);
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
		return (tab === 'waiting' ? waiting : data.devices).filter(
			(d) =>
				(!statusFilter.length || statusFilter.includes(d.status)) &&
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

	const open = (d: Device) => goto(resolve('/(app)/agents/[id]', { id: d.id }));
</script>

<svelte:head>
	<title>Agents · Huxley</title>
</svelte:head>

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Agents</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Devices running the Huxley agent. Each one reports its inventory and runs only the scripts
				its organization's signed policy and approvers allow.
			</p>
		</div>
		<div class="ml-auto">
			<Button variant="secondary" href={resolve('/(app)/settings/agents')}>
				<Settings size={15} /> Enrolment and approvers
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
		{#if waiting.length && tab !== 'waiting'}
			<div
				class="mb-3 flex items-center gap-2.5 rounded-card bg-warning-soft px-3.5 py-2.5 text-[13.5px] font-semibold text-warning"
				role="alert"
			>
				<ShieldAlert size={15} />
				<span>
					{waiting.length}
					{waiting.length === 1 ? 'device is' : 'devices are'} waiting for a decision.
				</span>
				<button type="button" class="ml-auto hover:underline" onclick={() => (tab = 'waiting')}>
					Show
				</button>
			</div>
		{/if}

		<div class="mb-3 flex gap-0.5 overflow-x-auto border-b border-border" role="tablist">
			{#each [['all', 'All devices', data.devices.length], ...(waiting.length ? [['waiting', 'Needs a decision', waiting.length]] : [])] as [t, label, n] (t)}
				<button
					type="button"
					role="tab"
					aria-selected={tab === t}
					class="-mb-px flex items-center gap-1.5 border-b-2 px-3 py-2 font-semibold whitespace-nowrap {tab ===
					t
						? 'border-fg text-fg'
						: 'border-transparent text-fg-subtle hover:text-fg'}"
					onclick={() => (tab = t as typeof tab)}
				>
					{label}<span
						class="font-mono text-xs font-medium {t === 'waiting'
							? 'text-warning'
							: 'text-fg-subtle'}"
					>
						{n}
					</span>
				</button>
			{/each}
		</div>

		<div class="mb-2.5 flex flex-wrap items-center gap-2">
			<label
				class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
			>
				<Search size={15} aria-hidden="true" />
				<input
					class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
					placeholder="Search devices"
					aria-label="Search devices"
					autocomplete="off"
					bind:value={query}
				/>
			</label>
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
					class="text-[13px] text-fg-subtle hover:text-fg hover:underline"
					onclick={() => {
						query = '';
						statusFilter = [];
						osFilter = [];
						orgFilter = [];
					}}
				>
					Clear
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
						Settings → Huxley agent
					</a>
					and install the agent with it.
				</p>
			</div>
		{:else if !shown.length}
			<div class="rounded-card border border-border bg-surface p-10 text-center text-fg-subtle">
				No devices match.
			</div>
		{:else}
			<div class="overflow-x-auto rounded-card border border-border bg-surface">
				<table class="w-full min-w-[960px] border-collapse text-sm" aria-label="Devices">
					<thead>
						<tr>
							{#each ['Device', 'Organization', 'Status', 'Agent', 'Can run', 'Last seen'] as h (h)}
								<th
									class="border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
								>
									{h}
								</th>
							{/each}
						</tr>
					</thead>
					<tbody>
						{#each shown as d (d.id)}
							{@const s = deviceStatus(d.status)}
							<tr
								class="cursor-pointer border-b border-border last:border-b-0 hover:bg-surface-sunken {d.status ===
								'revoked'
									? 'opacity-60'
									: ''}"
								onclick={() => open(d)}
							>
								<td class="h-14 px-2.5">
									<a
										href={resolve('/(app)/agents/[id]', { id: d.id })}
										class="font-bold text-fg hover:underline"
										onclick={(e) => e.stopPropagation()}
									>
										{d.hostname}
									</a>
									<div class="mt-px text-[12.5px] text-fg-subtle">
										{osLabel(d.os)}{d.osVersion ? ` ${d.osVersion}` : ''}{d.arch
											? ` · ${d.arch}`
											: ''}
									</div>
								</td>
								<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
									{orgName.get(d.orgId) ?? 'Another organization'}
								</td>
								<td class="px-2.5 whitespace-nowrap">
									<Chip tone={s.tone}>
										<span class="mr-1 size-[7px] rounded-full bg-current"></span>{s.label}
									</Chip>
								</td>
								<td class="px-2.5 font-mono text-[12.5px] whitespace-nowrap text-fg-muted">
									{d.agentVersion ?? '—'}
								</td>
								<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
									{ceilingLabel(d.ceiling)}
								</td>
								<td class="px-2.5 text-[13px] whitespace-nowrap">
									{#if d.lastSeenAt}{ago(d.lastSeenAt)}{:else}<span class="text-fg-subtle">
											Never
										</span>{/if}
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	{/if}
</div>
