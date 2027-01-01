<!-- Skill gaps: thin coverage, unqualified work, expiring certifications. -->
<script lang="ts">
	import { Badge, Card, EmptyState, Table, Th, TableView } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	let { gaps }: { gaps: components['schemas']['SkillGapInsights'] } = $props();

	const coverageView = new TableView(() => gaps.coverage, {
		work: (c) => c.name,
		needs: (c) => c.requirements.join(', '),
		qualified: (c) => c.qualified.length
	});
</script>

<div class="flex flex-col gap-4">
	<Card title="What to Act On">
		{#if gaps.summary.length === 0}
			<p class="text-sm text-fg-muted">
				No gaps: every queue and ticket type with requirements has more than one qualified person,
				recent work met its requirements, and no certification expires in the next 60 days.
			</p>
		{:else}
			<ul class="flex list-disc flex-col gap-1 pl-5 text-sm text-fg" aria-label="Findings">
				{#each gaps.summary as line (line)}<li>{line}</li>{/each}
			</ul>
		{/if}
	</Card>

	<Card
		title="Who Can Do the Work"
		description="Queues and ticket types with requirements, and who meets all of them."
	>
		{#if gaps.coverage.length === 0}
			<EmptyState
				title="No requirements yet"
				description="Set what queues and ticket types need under Settings."
			/>
		{:else}
			<Table view={coverageView} noun="kinds of work" card={false} aria-label="Coverage">
				<thead>
					<tr>
						<Th sort="work">Work</Th>
						<Th sort="needs">Needs</Th>
						<Th sort="qualified">Qualified</Th>
					</tr>
				</thead>
				<tbody>
					{#each coverageView.shown as c (c.targetId)}
						<tr class="border-t align-top">
							<td class="text-fg">{c.name}</td>
							<td class="text-fg-muted">{c.requirements.join(', ')}</td>
							<td class="text-fg">
								<span class="flex flex-wrap items-center gap-2">
									<Badge
										tone={c.qualified.length === 0
											? 'danger'
											: c.qualified.length === 1
												? 'warning'
												: 'success'}
									>
										{c.qualified.length} of {c.pool}
									</Badge>
									{c.qualified.join(', ')}
								</span>
							</td>
						</tr>
					{/each}
				</tbody>
			</Table>
		{/if}
	</Card>

	{#if gaps.unqualified.length > 0}
		<Card
			title="Work Done Without Its Requirements"
			description="Of the last 200 tickets resolved in 90 days."
		>
			<ul class="flex flex-col gap-1 text-sm" aria-label="Unqualified work">
				{#each gaps.unqualified as u (u.requirement)}
					<li class="text-fg">
						<strong>{u.requirement}</strong>: {u.tickets} ticket{u.tickets === 1 ? '' : 's'}, by {u.people.join(
							', '
						)}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}

	{#if gaps.expiring.length > 0}
		<Card title="Certifications Expiring in 60 Days">
			<ul class="flex flex-col gap-1 text-sm" aria-label="Expiring certifications">
				{#each gaps.expiring as e (`${e.userId}:${e.certification}`)}
					<li class="text-fg">
						{e.person}'s {e.certification}, {new Date(
							`${e.expiresOn}T00:00:00`
						).toLocaleDateString()}
						{#if e.uncovers.length > 0}
							<span class="text-danger">
								: nobody else is qualified for {e.uncovers.join(', ')}
							</span>
						{/if}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>
