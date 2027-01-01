<!--
	Network discovery scans, newest first (ADR-158): which collector ran
	each, what it was asked to scan and refused, and what it found.
-->
<script lang="ts">
	import { Badge, Table, Th, TableView } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { scanStatus } from './scans.ts';

	type Scan = components['schemas']['DiscoveryScan'];

	let {
		scans,
		showOrg = false,
		showCollector = true,
		label = 'Discovery scans'
	}: { scans: Scan[]; showOrg?: boolean; showCollector?: boolean; label?: string } = $props();

	const at = (t: string | null | undefined) => (t ? new Date(t).toLocaleString() : '');

	const view = new TableView(() => scans, {
		started: (s) => s.createdAt,
		profile: (s) => s.profileName ?? s.source,
		client: (s) => s.orgName,
		collector: (s) => s.deviceHostname,
		ranges: (s) => s.ranges.join(', '),
		status: (s) => scanStatus(s).label,
		hosts: (s) => s.hosts,
		finished: (s) => s.finishedAt
	});
</script>

<Table {view} noun="scans" aria-label={label}>
	<thead>
		<tr>
			<Th sort="started">Started</Th>
			<Th sort="profile">Profile</Th>
			{#if showOrg}<Th sort="client" class="hidden md:table-cell">Client</Th>{/if}
			{#if showCollector}<Th sort="collector">Collector</Th>{/if}
			<Th sort="ranges" class="hidden md:table-cell">Ranges</Th>
			<Th sort="status">Status</Th>
			<Th sort="hosts" align="right">Hosts</Th>
			<Th sort="finished" class="hidden lg:table-cell">Finished</Th>
		</tr>
	</thead>
	<tbody>
		{#each view.shown as s (s.id)}
			{@const st = scanStatus(s)}
			<tr class="align-top" aria-label="Scan {at(s.createdAt)}">
				<td class="text-[13px] whitespace-nowrap text-fg-muted">{at(s.createdAt)}</td>
				<td class="text-[13px] text-fg">
					{s.profileName ?? (s.source === 'agent' ? 'Scan now' : `Import (${s.source})`)}
					{#if s.siteName}<span class="block text-xs text-fg-subtle">{s.siteName}</span>{/if}
				</td>
				{#if showOrg}
					<td class="hidden text-[13px] text-fg-muted md:table-cell">{s.orgName}</td>
				{/if}
				{#if showCollector}
					<td class="text-[13px] text-fg-muted">{s.deviceHostname ?? ''}</td>
				{/if}
				<td class="hidden font-mono text-xs text-fg-muted md:table-cell">
					{s.ranges.join(', ')}
					{#if s.refusedRanges.length}
						<span class="block font-sans text-warning">
							Refused by the device: {s.refusedRanges.join(', ')}
						</span>
					{/if}
				</td>
				<td>
					<Badge tone={st.tone}>{st.label}</Badge>
					{#if s.reason}
						<span class="mt-1 block max-w-xs text-xs text-fg-subtle">{s.reason}</span>
					{/if}
				</td>
				<td class="text-right text-[13px] text-fg tabular-nums">{s.hosts}</td>
				<td class="hidden text-[13px] whitespace-nowrap text-fg-muted lg:table-cell">
					{at(s.finishedAt)}
				</td>
			</tr>
		{/each}
	</tbody>
</Table>
