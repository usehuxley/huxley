<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Badge, Card, EmptyState } from '@usehuxley/ui';
	import WorkList from '#lib/advisory/WorkList.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let o = $derived(data.overview);
	const tone = (s: number | null | undefined) =>
		s == null ? 'neutral' : s >= 80 ? 'success' : s >= 60 ? 'warning' : 'danger';
</script>

<PageTitle title="Compliance overview" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			Compliance overview
		</h1>
		<p class="mt-1 text-sm text-fg-subtle">Posture across programs, and what needs attention.</p>
	</div>
	<Card
		title="Programs"
		description="Weakest first. Each framework's posture: met, with partly met counting half."
	>
		{#if o.programs.length === 0}
			<EmptyState title="No programs" description="Start one under Programs." />
		{:else}
			<ul class="divide-y divide-border" aria-label="Program posture">
				{#each o.programs as p (p.programId)}
					<li class="flex flex-wrap items-center gap-2 py-2">
						<a
							href={resolve('/(app)/compliance/programs/[id]', { id: p.programId })}
							class="min-w-0 flex-1 text-sm text-fg hover:underline"
						>
							{p.name} <span class="text-xs text-fg-subtle">· {p.orgName}</span>
						</a>
						{#each p.frameworks as f (f.name)}
							<Badge tone={tone(f.score)}>{f.name} {f.score}%</Badge>
						{/each}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
	<div class="grid gap-5 lg:grid-cols-2">
		<WorkList title="Evidence expiring in 30 days" items={o.expiringEvidence} />
		<WorkList
			title="Findings overdue"
			description="POA&M items past their date."
			items={o.overdueFindings}
		/>
		<WorkList title="Risks above appetite" items={o.risksOverAppetite} />
		<WorkList title="Evidence requests open" items={o.openRequests} />
		<WorkList
			title="Policies"
			description="Reviews due, or people who haven't read the current version."
			items={o.policies}
		/>
		<WorkList title="Vendors" description="Reviews due, or expired documents." items={o.vendors} />
	</div>
</div>
