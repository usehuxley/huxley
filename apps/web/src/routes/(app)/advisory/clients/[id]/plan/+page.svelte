<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		EFFORTS,
		INITIATIVE_STATUSES,
		PRIORITIES,
		REC_STATUSES,
		labelOf,
		money,
		quarterOptions,
		recTone
	} from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let rm = $derived(data.roadmap);
	let addingRec = $state(false);
	let addingInit = $state(false);
	const quarters = quarterOptions(new Date(), 16);
	let inits = $derived([
		{ value: '', label: 'None' },
		...rm.initiatives.map((i) => ({ value: i.id, label: i.title }))
	]);
	let recById = $derived(new Map(rm.recommendations.map((r) => [r.id, r])));
	const qLabel = (q: string | null | undefined) =>
		q ? `Q${q.slice(6)} ${q.slice(0, 4)}` : 'Not scheduled';
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
	const workLink = (r: (typeof rm.recommendations)[number]) =>
		r.opportunityId
			? {
					href: resolve('/(app)/sales/opportunities/[id]', { id: r.opportunityId }),
					label: `Opportunity (${r.opportunityStatus})`
				}
			: r.projectId
				? {
						href: resolve('/(app)/projects/[id]', { id: r.projectId }),
						label: `Project (${r.projectStatus})`
					}
				: r.ticketId
					? {
							href: resolve('/(app)/tickets/[id]', { id: r.ticketId }),
							label: `${r.ticketReference} (${r.ticketStatus})`
						}
					: null;
</script>

<PageTitle title={`Plan · ${data.profile.orgName}`} />

{#snippet recRow(r: (typeof rm.recommendations)[number])}
	{@const work = workLink(r)}
	<li class="py-2">
		<details>
			<summary class="flex cursor-pointer flex-wrap items-center gap-2 text-sm">
				<span class="flex-1 font-medium text-fg">{r.title}</span>
				<span class="text-xs text-fg-subtle">
					{money(r.oneTimeCost, r.currency)}{#if Number(r.recurringCost) > 0}
						+ {money(r.recurringCost, r.currency)}/mo{/if} · {qLabel(r.targetQuarter)}
				</span>
				<Badge>{labelOf(PRIORITIES, r.priority)}</Badge>
				<Badge tone={recTone(r.status)}>{labelOf(REC_STATUSES, r.status)}</Badge>
			</summary>
			<div class="mt-2 flex flex-col gap-3 pl-2 text-sm">
				{#if r.description}<p class="text-fg-muted">{r.description}</p>{/if}
				{#if r.standardQuestion}<p class="text-xs text-fg-subtle">
						From the standard: {r.standardQuestion}
					</p>{/if}
				{#if r.riskId}
					<p class="text-xs">
						<a
							href={resolve('/(app)/compliance/risks/[id]', { id: r.riskId })}
							class="text-accent hover:underline"
						>
							Risk: {r.riskTitle}
						</a>
					</p>
				{/if}
				{#if r.decidedAt}
					<p class="text-xs text-fg-subtle">
						{labelOf(REC_STATUSES, r.status)} by {r.decidedByName}{r.decidedInPortal
							? ' in the portal'
							: ''},
						{new Date(r.decidedAt).toLocaleDateString()}{#if r.decisionNote}: “{r.decisionNote}”{/if}
					</p>
				{/if}
				{#if work}<p class="text-xs">
						<a href={work.href} class="text-accent hover:underline">{work.label}</a>
					</p>{/if}
				{#if data.canAdvise}
					<form
						method="POST"
						action="?/saveRec"
						class="grid gap-2 sm:grid-cols-3"
						use:enhance={toasted()}
					>
						<input type="hidden" name="id" value={r.id} />
						<Field label="Title" for="t-{r.id}" class="sm:col-span-3">
							<Input id="t-{r.id}" name="title" required maxlength={300} value={r.title} />
						</Field>
						<Field label="Description" for="d-{r.id}" class="sm:col-span-3">
							<textarea id="d-{r.id}" name="description" rows="2" maxlength={10000} class={box}
								>{r.description ?? ''}</textarea
							>
						</Field>
						<Field label="Priority" for="p-{r.id}">
							<Select id="p-{r.id}" name="priority" value={r.priority} options={[...PRIORITIES]} />
						</Field>
						<Field label="One-time cost" for="o-{r.id}">
							<Input id="o-{r.id}" name="oneTimeCost" inputmode="decimal" value={r.oneTimeCost} />
						</Field>
						<Field label="Monthly cost" for="m-{r.id}">
							<Input
								id="m-{r.id}"
								name="recurringCost"
								inputmode="decimal"
								value={r.recurringCost}
							/>
						</Field>
						<Field label="Effort" for="e-{r.id}">
							<Select id="e-{r.id}" name="effort" value={r.effort ?? ''} options={[...EFFORTS]} />
						</Field>
						<Field label="Target quarter" for="q-{r.id}">
							<Select
								id="q-{r.id}"
								name="targetQuarter"
								value={r.targetQuarter ?? ''}
								options={quarters}
							/>
						</Field>
						<Field label="Initiative" for="i-{r.id}">
							<Select
								id="i-{r.id}"
								name="initiativeId"
								value={r.initiativeId ?? ''}
								options={inits}
							/>
						</Field>
						{#if r.status === 'draft' || r.status === 'proposed'}
							<label class="flex items-center gap-2 text-fg sm:col-span-3">
								<input
									type="checkbox"
									name="status"
									value="proposed"
									checked={r.status === 'proposed'}
								/> Proposed to the client (they see it in the portal)
							</label>
						{/if}
						<div class="flex gap-2 sm:col-span-3"><Button type="submit">Save</Button></div>
					</form>
					{#if r.status === 'draft' || r.status === 'proposed'}
						<form method="POST" action="?/deleteRec" use:enhance={toasted()}>
							<input type="hidden" name="id" value={r.id} />
							<Button type="submit" variant="ghost" size="sm">Delete It</Button>
						</form>
					{/if}
					{#if (r.status === 'proposed' || r.status === 'deferred' || r.status === 'approved') && !work}
						<form
							method="POST"
							action="?/decide"
							class="flex flex-wrap items-end gap-2 border-t border-border pt-2"
							use:enhance={toasted()}
						>
							<input type="hidden" name="id" value={r.id} />
							<Field label="The client's decision" for="dc-{r.id}">
								<Select
									id="dc-{r.id}"
									name="decision"
									options={[
										{ value: 'approve', label: 'Approve' },
										{ value: 'defer', label: 'Defer' },
										{ value: 'decline', label: 'Decline' }
									]}
								/>
							</Field>
							<Field label="Who decided" for="who-{r.id}">
								<Input id="who-{r.id}" name="onBehalfOf" maxlength={200} />
							</Field>
							<Field label="Note" for="nt-{r.id}">
								<Input id="nt-{r.id}" name="note" maxlength={4000} />
							</Field>
							<Button type="submit">Record the Decision</Button>
						</form>
					{/if}
					{#if r.status === 'approved' && !work}
						<div class="flex flex-wrap gap-2 border-t border-border pt-2">
							{#each [{ into: 'opportunity', ok: data.can.opportunity, label: 'Make an Opportunity' }, { into: 'project', ok: data.can.project, label: 'Make a Project' }, { into: 'ticket', ok: data.can.ticket, label: 'Make a Ticket' }] as c (c.into)}
								{#if c.ok}
									<form method="POST" action="?/convertRec" use:enhance={toasted()}>
										<input type="hidden" name="id" value={r.id} />
										<input type="hidden" name="into" value={c.into} />
										<Button type="submit" size="sm">{c.label}</Button>
									</form>
								{/if}
							{/each}
							<form method="POST" action="?/done" use:enhance={toasted()}>
								<input type="hidden" name="id" value={r.id} />
								<Button type="submit" size="sm" variant="ghost">Mark Done</Button>
							</form>
						</div>
					{/if}
					{#if r.status === 'approved' && work}
						<form method="POST" action="?/done" use:enhance={toasted()}>
							<input type="hidden" name="id" value={r.id} />
							<Button type="submit" size="sm" variant="ghost">Mark Done</Button>
						</form>
					{/if}
					{#if r.status === 'declined' && data.can.risk && !r.riskId}
						<form method="POST" action="?/risk" use:enhance={toasted()}>
							<input type="hidden" name="id" value={r.id} />
							<Button type="submit" size="sm">Record It as a Risk</Button>
						</form>
					{/if}
				{/if}
			</div>
		</details>
	</li>
{/snippet}

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a
				href={resolve('/(app)/advisory/clients/[id]', { id: data.profile.orgId })}
				class="text-sm text-fg-muted hover:text-fg"
			>
				{data.profile.orgName}
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Plan</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Recommendations, grouped into initiatives on the roadmap. Proposed ones show in the client's
				portal for a decision.
			</p>
		</div>
		{#if data.canAdvise}
			<div class="ml-auto flex flex-wrap gap-2">
				<form method="POST" action="?/suggest" use:enhance={toasted()}>
					<Button type="submit">Suggest From Misalignments and Risks</Button>
				</form>
				<Button onclick={() => (addingInit = true)}><Plus size={16} /> Initiative</Button>
				<Button variant="primary" onclick={() => (addingRec = true)}>
					<Plus size={16} /> Recommendation
				</Button>
			</div>
		{/if}
	</div>

	<Card title="Roadmap">
		<div class="overflow-x-auto">
			<table class="w-full min-w-[48rem] table-fixed text-sm" aria-label="Roadmap">
				<thead>
					<tr>
						<th scope="col" class="w-48 text-left font-medium text-fg-muted">Initiative</th>
						{#each rm.quarters as q (q.quarter)}
							<th scope="col" class="text-left font-medium text-fg-muted">
								{qLabel(q.quarter)}
								<span class="block text-xs font-normal text-fg-subtle">{money(q.oneTimeCost)}</span>
							</th>
						{/each}
					</tr>
				</thead>
				<tbody>
					{#each rm.initiatives.filter((i) => i.startQuarter) as i (i.id)}
						<tr>
							<th scope="row" class="truncate py-1 pr-2 text-left font-normal text-fg">
								{i.title}
							</th>
							{#each rm.quarters as q (q.quarter)}
								<td class="py-1">
									{#if q.initiatives.includes(i.id)}
										<div
											class="h-6 rounded-control bg-accent/20 px-2 text-xs leading-6 text-fg"
											title="{i.title}: {labelOf(INITIATIVE_STATUSES, i.status)}"
										>
											{#if i.startQuarter === q.quarter}{labelOf(
													INITIATIVE_STATUSES,
													i.status
												)}{/if}
										</div>
									{/if}
								</td>
							{/each}
						</tr>
					{/each}
					<tr>
						<th scope="row" class="py-1 pr-2 text-left font-normal text-fg-muted">
							Other recommendations
						</th>
						{#each rm.quarters as q (q.quarter)}
							<td class="py-1 align-top text-xs text-fg">
								{#each q.recommendations as id (id)}
									<div class="truncate" title={recById.get(id)?.title}>
										{recById.get(id)?.title}
									</div>
								{/each}
							</td>
						{/each}
					</tr>
				</tbody>
			</table>
		</div>
	</Card>

	{#each rm.initiatives as i (i.id)}
		{@const recs = rm.recommendations.filter((r) => r.initiativeId === i.id)}
		<Card
			title={i.title}
			description="{qLabel(i.startQuarter)}{i.endQuarter && i.endQuarter !== i.startQuarter
				? ` to ${qLabel(i.endQuarter)}`
				: ''} · {money(i.oneTimeCost)} one-time{Number(i.recurringCost) > 0
				? ` + ${money(i.recurringCost)}/mo`
				: ''} · {i.approved} of {i.recommendations} approved"
		>
			{#snippet actions()}
				<Badge>{labelOf(INITIATIVE_STATUSES, i.status)}</Badge>
			{/snippet}
			{#if i.description}<p class="mb-2 text-sm text-fg-muted">{i.description}</p>{/if}
			{#if i.opportunityId}
				<p class="text-xs">
					<a
						href={resolve('/(app)/sales/opportunities/[id]', { id: i.opportunityId })}
						class="text-accent hover:underline"
					>
						Opportunity ({i.opportunityStatus})
					</a>
				</p>
			{/if}
			{#if i.projectId}
				<p class="text-xs">
					<a
						href={resolve('/(app)/projects/[id]', { id: i.projectId })}
						class="text-accent hover:underline"
					>
						Project ({i.projectStatus})
					</a>
				</p>
			{/if}
			<ul class="divide-y divide-border" aria-label="Recommendations in {i.title}">
				{#each recs as r (r.id)}{@render recRow(r)}{:else}<li class="py-2 text-sm text-fg-muted">
						No recommendations in it yet.
					</li>{/each}
			</ul>
			{#if data.canAdvise}
				<details class="mt-2 border-t border-border pt-2">
					<summary class="cursor-pointer text-sm text-fg-muted">Change or reschedule it</summary>
					<form
						method="POST"
						action="?/saveInitiative"
						class="mt-2 grid gap-2 sm:grid-cols-3"
						use:enhance={toasted()}
					>
						<input type="hidden" name="id" value={i.id} />
						<Field label="Title" for="it-{i.id}">
							<Input id="it-{i.id}" name="title" required maxlength={200} value={i.title} />
						</Field>
						<Field label="Starts" for="is-{i.id}">
							<Select
								id="is-{i.id}"
								name="startQuarter"
								value={i.startQuarter ?? ''}
								options={quarters}
							/>
						</Field>
						<Field label="Ends" for="ie-{i.id}">
							<Select
								id="ie-{i.id}"
								name="endQuarter"
								value={i.endQuarter ?? ''}
								options={quarters}
							/>
						</Field>
						<Field label="Description" for="id-{i.id}" class="sm:col-span-3">
							<textarea id="id-{i.id}" name="description" rows="2" maxlength={10000} class={box}
								>{i.description ?? ''}</textarea
							>
						</Field>
						<div class="sm:col-span-3"><Button type="submit">Save</Button></div>
					</form>
					<div class="mt-2 flex flex-wrap gap-2">
						{#if !i.opportunityId && !i.projectId && i.approved > 0}
							{#if data.can.opportunity}
								<form method="POST" action="?/convertInitiative" use:enhance={toasted()}>
									<input type="hidden" name="id" value={i.id} /><input
										type="hidden"
										name="into"
										value="opportunity"
									/>
									<Button type="submit" size="sm">Make an Opportunity</Button>
								</form>
							{/if}
							{#if data.can.project}
								<form method="POST" action="?/convertInitiative" use:enhance={toasted()}>
									<input type="hidden" name="id" value={i.id} /><input
										type="hidden"
										name="into"
										value="project"
									/>
									<Button type="submit" size="sm">Make a Project</Button>
								</form>
							{/if}
						{/if}
						<form method="POST" action="?/deleteInitiative" use:enhance={toasted()}>
							<input type="hidden" name="id" value={i.id} />
							<Button type="submit" size="sm" variant="ghost">Delete the Initiative</Button>
						</form>
					</div>
				</details>
			{/if}
		</Card>
	{/each}

	<Card title="Recommendations" description="Not in an initiative.">
		{@const loose = rm.recommendations.filter((r) => !r.initiativeId)}
		{#if loose.length === 0}
			<EmptyState
				title="None"
				description="Add one, or suggest them from misaligned standards and open risks."
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Recommendations">
				{#each loose as r (r.id)}{@render recRow(r)}{/each}
			</ul>
		{/if}
	</Card>

	{#if data.decided.length > 0}
		<Card title="Declined and Done">
			<ul class="divide-y divide-border" aria-label="Declined and done">
				{#each data.decided as r (r.id)}{@render recRow(r)}{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={addingRec} title="Add a Recommendation">
	<form
		id="rec-form"
		method="POST"
		action="?/addRec"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted(() => (addingRec = false))}
	>
		<Field label="Recommendation" for="nr-title" class="sm:col-span-2">
			<Input
				id="nr-title"
				name="title"
				required
				maxlength={300}
				placeholder="Replace the 2017 file server"
			/>
		</Field>
		<Field label="Why, in business terms" for="nr-description" class="sm:col-span-2">
			<textarea id="nr-description" name="description" rows="3" maxlength={10000} class={box}
			></textarea>
		</Field>
		<Field label="Priority" for="nr-priority">
			<Select id="nr-priority" name="priority" value="medium" options={[...PRIORITIES]} />
		</Field>
		<Field label="Target quarter" for="nr-quarter">
			<Select id="nr-quarter" name="targetQuarter" options={quarters} />
		</Field>
		<Field label="One-time cost" for="nr-one">
			<Input id="nr-one" name="oneTimeCost" inputmode="decimal" />
		</Field>
		<Field label="Monthly cost" for="nr-monthly">
			<Input id="nr-monthly" name="recurringCost" inputmode="decimal" />
		</Field>
		<Field label="Effort" for="nr-effort">
			<Select id="nr-effort" name="effort" options={[...EFFORTS]} />
		</Field>
		<Field label="Initiative" for="nr-initiative">
			<Select id="nr-initiative" name="initiativeId" options={inits} />
		</Field>
		<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
			<input type="checkbox" name="status" value="proposed" /> Propose it to the client now
		</label>
	</form>
	{#snippet footer()}
		<Button onclick={() => (addingRec = false)}>Cancel</Button>
		<Button type="submit" form="rec-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={addingInit} title="Add an Initiative">
	<form
		id="init-form"
		method="POST"
		action="?/addInitiative"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted(() => (addingInit = false))}
	>
		<Field label="Initiative" for="ni-title" class="sm:col-span-2">
			<Input
				id="ni-title"
				name="title"
				required
				maxlength={200}
				placeholder="Server refresh 2027"
			/>
		</Field>
		<Field label="Starts" for="ni-start">
			<Select id="ni-start" name="startQuarter" options={quarters} />
		</Field>
		<Field label="Ends" for="ni-end">
			<Select id="ni-end" name="endQuarter" options={quarters} />
		</Field>
		<Field label="Description" for="ni-description" class="sm:col-span-2">
			<textarea id="ni-description" name="description" rows="2" maxlength={10000} class={box}
			></textarea>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (addingInit = false)}>Cancel</Button>
		<Button type="submit" form="init-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>
