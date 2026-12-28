<!--
	Network discovery scans, newest first (ADR-158): which collector ran
	each, what it was asked to scan and refused, and what it found.
-->
<script lang="ts">
	import { Badge } from '@usehuxley/ui';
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
	const TH =
		'border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle';
</script>

<div class="overflow-x-auto rounded-card border border-border bg-surface">
	<table class="w-full border-collapse text-sm" aria-label={label}>
		<thead>
			<tr>
				<th class={TH}>Started</th>
				<th class={TH}>Profile</th>
				{#if showOrg}<th class="{TH} hidden md:table-cell">Client</th>{/if}
				{#if showCollector}<th class={TH}>Collector</th>{/if}
				<th class="{TH} hidden md:table-cell">Ranges</th>
				<th class={TH}>Status</th>
				<th class="{TH} text-right">Hosts</th>
				<th class="{TH} hidden lg:table-cell">Finished</th>
			</tr>
		</thead>
		<tbody>
			{#each scans as s (s.id)}
				{@const st = scanStatus(s)}
				<tr
					class="border-b border-border align-top last:border-b-0"
					aria-label="Scan {at(s.createdAt)}"
				>
					<td class="px-2.5 py-2 text-[13px] whitespace-nowrap text-fg-muted">{at(s.createdAt)}</td>
					<td class="px-2.5 py-2 text-[13px] text-fg">
						{s.profileName ?? (s.source === 'agent' ? 'Scan now' : `Import (${s.source})`)}
						{#if s.siteName}<span class="block text-xs text-fg-subtle">{s.siteName}</span>{/if}
					</td>
					{#if showOrg}
						<td class="hidden px-2.5 py-2 text-[13px] text-fg-muted md:table-cell">{s.orgName}</td>
					{/if}
					{#if showCollector}
						<td class="px-2.5 py-2 text-[13px] text-fg-muted">{s.deviceHostname ?? ''}</td>
					{/if}
					<td class="hidden px-2.5 py-2 font-mono text-xs text-fg-muted md:table-cell">
						{s.ranges.join(', ')}
						{#if s.refusedRanges.length}
							<span class="block font-sans text-warning">
								Refused by the device: {s.refusedRanges.join(', ')}
							</span>
						{/if}
					</td>
					<td class="px-2.5 py-2">
						<Badge tone={st.tone}>{st.label}</Badge>
						{#if s.reason}
							<span class="mt-1 block max-w-xs text-xs text-fg-subtle">{s.reason}</span>
						{/if}
					</td>
					<td class="px-2.5 py-2 text-right text-[13px] text-fg tabular-nums">{s.hosts}</td>
					<td class="hidden px-2.5 py-2 text-[13px] whitespace-nowrap text-fg-muted lg:table-cell">
						{at(s.finishedAt)}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>
