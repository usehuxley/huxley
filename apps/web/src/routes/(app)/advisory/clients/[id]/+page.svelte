<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		ALIGNMENT_STATUSES,
		PRIORITIES,
		STAKEHOLDER_ROLES,
		alignmentTone,
		labelOf,
		scoreTone
	} from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let p = $derived(data.profile);
	let score = $derived(data.alignment.score);
	let groups = $derived.by(() => {
		const order: string[] = [];
		const by: Record<string, typeof data.alignment.standards> = {};
		for (const s of data.alignment.standards) {
			if (!by[s.category]) {
				by[s.category] = [];
				order.push(s.category);
			}
			by[s.category].push(s);
		}
		return order.map((c) => [c, by[c]] as const);
	});
	let people = $derived([
		{ value: '', label: 'Nobody' },
		...(data.people.some((x) => x.value === data.me.id)
			? []
			: [{ value: data.me.id, label: data.me.name }]),
		...data.people
	]);
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
	const pct = (v: number | null | undefined) => (v == null ? '—' : `${Math.round(v)}%`);
	const names = (list: { name: string }[]) => list.map((a) => a.name).join(', ');
	// The advisory roles on the client's account team, first added first.
	let advisors = $derived([
		{ role: 'vCIO', people: p.vcios },
		{ role: 'vCISO', people: p.vcisos },
		{ role: 'Account Manager', people: p.accountManagers }
	]);
</script>

<PageTitle title={`${p.orgName} · Advisory`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/advisory/clients')} class="text-sm text-fg-muted hover:text-fg">
				Advised Clients
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{p.orgName}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>
					{p.tierName ?? 'No tier'}{#if p.vcios.length > 0}
						· vCIO {names(p.vcios)}{/if}
				</span>
				<Badge tone={scoreTone(score.score)}>
					{score.score == null ? 'Not scored yet' : `${pct(score.score)} aligned`}
				</Badge>
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			<a
				href={resolve('/(app)/advisory/clients/[id]/plan', { id: p.orgId })}
				class="inline-flex items-center rounded-control border border-border-strong px-3 py-1.5 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				Plan and Roadmap
			</a>
			<a
				href={resolve('/(app)/advisory/clients/[id]/budget', { id: p.orgId })}
				class="inline-flex items-center rounded-control border border-border-strong px-3 py-1.5 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				Budget
			</a>
			{#if data.canAdvise}
				<form method="POST" action="?/checks" use:enhance={toasted()}>
					<Button type="submit">Run Checks</Button>
				</form>
			{/if}
		</div>
	</div>

	<div class="grid gap-5 lg:grid-cols-[1fr_20rem]">
		<Card title="Alignment" description="Each standard that applies to this client, by category.">
			{#if score.categories.length > 0}
				<ul class="mb-4 flex flex-wrap gap-2" aria-label="Category scores">
					{#each score.categories as c (c.category)}
						<li class="rounded-control border border-border px-3 py-1.5 text-sm">
							<span class="text-fg">{c.category}</span>
							<Badge tone={scoreTone(c.score)}>{pct(c.score)}</Badge>
						</li>
					{/each}
				</ul>
			{/if}
			{#if groups.length === 0}
				<EmptyState
					title="No standards apply"
					description="Install the MSP standards library pack, or add standards, under Standards."
				/>
			{/if}
			{#each groups as [category, standards] (category)}
				<h3 class="mt-3 mb-1 text-sm font-semibold text-fg">{category}</h3>
				<ul class="divide-y divide-border" aria-label={category}>
					{#each standards as s (s.standardId)}
						<li class="py-2">
							<details>
								<summary class="flex cursor-pointer flex-wrap items-center gap-2 text-sm">
									<span class="flex-1 text-fg">{s.question}</span>
									{#if s.checkedAt}<Badge tone={s.checkAligned ? 'success' : 'danger'}>
											Checked
										</Badge>{/if}
									{#if s.due && s.status !== 'not_applicable'}<Badge tone="warning">Due</Badge>{/if}
									<Badge tone={alignmentTone(s.status)}>
										{labelOf(ALIGNMENT_STATUSES, s.status)}
									</Badge>
								</summary>
								<div class="mt-2 flex flex-col gap-2 pl-2 text-sm text-fg-muted">
									<p>
										<span class="font-medium text-fg">
											{labelOf(PRIORITIES, s.priority)} priority.
										</span>
										{s.why ?? ''}
									</p>
									{#if s.howToCheck}<p>
											<span class="font-medium text-fg">How to check:</span>
											{s.howToCheck}
										</p>{/if}
									{#if s.remedy}<p>
											<span class="font-medium text-fg">Remedy:</span>
											{s.remedy}
										</p>{/if}
									{#if s.checkSummary}
										<p>
											<span class="font-medium text-fg">Last check</span>
											({s.checkWorkflowName ?? 'a workflow'}, {new Date(
												s.checkedAt ?? ''
											).toLocaleString()}):
											{s.checkSummary}
										</p>
									{/if}
									{#if s.notes}<p><span class="font-medium text-fg">Notes:</span> {s.notes}</p>{/if}
									{#if s.reviewedAt}
										<p class="text-xs">
											Reviewed {new Date(s.reviewedAt).toLocaleDateString()}{#if s.reviewedByName}
												by {s.reviewedByName}{/if}{#if s.nextReviewOn}
												· next {s.nextReviewOn}{/if}
										</p>
									{/if}
									{#if data.canAdvise}
										<form
											method="POST"
											action="?/align"
											class="flex flex-wrap items-end gap-2"
											use:enhance={toasted()}
										>
											<input type="hidden" name="standardId" value={s.standardId} />
											<Field label="Status" for="st-{s.standardId}">
												<Select
													id="st-{s.standardId}"
													name="status"
													value={s.status}
													options={[...ALIGNMENT_STATUSES]}
												/>
											</Field>
											<Field label="Notes" for="notes-{s.standardId}" class="min-w-60 flex-1">
												<Input
													id="notes-{s.standardId}"
													name="notes"
													maxlength={10000}
													value={s.notes ?? ''}
												/>
											</Field>
											<Button type="submit">Record</Button>
										</form>
									{/if}
								</div>
							</details>
						</li>
					{/each}
				</ul>
			{/each}
		</Card>

		<div class="flex flex-col gap-5">
			<Card title="Alignment Reviews">
				{#if data.reviews.length > 0}
					<ul class="mb-3 divide-y divide-border text-sm" aria-label="Alignment reviews">
						{#each data.reviews as r (r.id)}
							<li class="flex items-center gap-2 py-1.5">
								<a
									href={resolve('/(app)/advisory/alignment-reviews/[id]', { id: r.id })}
									class="flex-1 text-fg hover:underline"
								>
									{r.title}
								</a>
								{#if r.status === 'open'}
									<Badge tone={r.overdue ? 'danger' : 'info'}>{r.answered}/{r.items}</Badge>
								{:else if r.status === 'completed'}
									<Badge tone={scoreTone(r.score)}>{pct(r.score)}</Badge>
								{:else}
									<Badge>Cancelled</Badge>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
				{#if data.canAdvise}
					<form method="POST" action="?/review" class="flex flex-col gap-2" use:enhance={toasted()}>
						<Field label="Title" for="rv-title">
							<Input id="rv-title" name="title" maxlength={200} placeholder="Q2 alignment review" />
						</Field>
						<Field label="Assigned to" for="rv-assignee">
							<Select id="rv-assignee" name="assigneeId" value={data.me.id} options={people} />
						</Field>
						<Field label="Due" for="rv-due"><Input id="rv-due" name="dueOn" type="date" /></Field>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" name="all" /> Every standard, not only those due
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" name="runChecks" checked /> Run checks first
						</label>
						<div><Button type="submit" variant="primary">Start a Review</Button></div>
					</form>
				{/if}
			</Card>

			<Card title="Business Reviews">
				{#if data.businessReviews.length > 0}
					<ul class="mb-3 divide-y divide-border text-sm" aria-label="Business reviews">
						{#each data.businessReviews as b (b.id)}
							<li class="flex items-center gap-2 py-1.5">
								<a
									href={resolve('/(app)/advisory/business-reviews/[id]', { id: b.id })}
									class="flex-1 text-fg hover:underline"
								>
									{b.title}
								</a>
								<Badge
									tone={b.status === 'delivered'
										? 'success'
										: b.status === 'cancelled'
											? 'neutral'
											: 'info'}
								>
									{b.status}
								</Badge>
							</li>
						{/each}
					</ul>
				{/if}
				{#if data.canAdvise && data.templates.length > 0}
					<form
						method="POST"
						action="?/businessReview"
						class="flex flex-col gap-2"
						use:enhance={toasted()}
					>
						<Field label="Template" for="br-template">
							<Select id="br-template" name="templateId" options={data.templates} />
						</Field>
						<input type="hidden" name="ownerId" value={data.me.id} />
						<div><Button type="submit">Prepare a Review</Button></div>
					</form>
				{/if}
			</Card>

			<Card title="Stakeholders">
				{#if p.stakeholders.length > 0}
					<ul class="mb-3 divide-y divide-border text-sm" aria-label="Stakeholders">
						{#each p.stakeholders as s (s.id)}
							<li class="flex items-center gap-2 py-1.5">
								<div class="flex-1">
									<span class="text-fg">{s.name}</span>
									<p class="text-xs text-fg-subtle">
										{labelOf(STAKEHOLDER_ROLES, s.role)}{#if s.title}
											· {s.title}{/if}
									</p>
								</div>
								{#if data.canAdvise}
									<form method="POST" action="?/removeStakeholder" use:enhance={toasted()}>
										<input type="hidden" name="stakeholderId" value={s.id} />
										<Button type="submit" variant="ghost" size="sm">Remove</Button>
									</form>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
				{#if data.canAdvise && data.contacts.length > 0}
					<form
						method="POST"
						action="?/stakeholder"
						class="flex flex-col gap-2"
						use:enhance={toasted()}
					>
						<Field label="Contact" for="sh-contact">
							<Select id="sh-contact" name="contactId" options={data.contacts} />
						</Field>
						<Field label="Role" for="sh-role">
							<Select id="sh-role" name="role" options={[...STAKEHOLDER_ROLES]} />
						</Field>
						<div><Button type="submit">Add</Button></div>
					</form>
				{/if}
			</Card>
		</div>
	</div>

	<Card
		title="Advisors"
		description="From the client's account team. Where a role has several people, the first added is the primary one: new business reviews are assigned to the first vCIO."
	>
		<dl class="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[max-content_1fr]" aria-label="Advisors">
			{#each advisors as a (a.role)}
				<dt class="font-medium text-fg-muted">{a.role}</dt>
				<dd class="text-fg">
					{#if a.people.length === 0}
						<span class="text-fg-subtle">Nobody</span>
					{:else}
						{names(a.people)}
					{/if}
				</dd>
			{/each}
		</dl>
		{#if data.canSeeTeam}
			<div class="mt-4 border-t border-border pt-4">
				<a
					href={resolve('/(app)/clients/[id]', { id: p.orgId })}
					class="inline-flex items-center rounded-control border border-border-strong px-3 py-1.5 text-sm font-medium text-fg hover:bg-surface-sunken"
				>
					Manage Account Team
				</a>
			</div>
		{/if}
	</Card>

	<Card title="Profile" description="Their service tier, goals and priorities.">
		<form
			method="POST"
			action="?/profile"
			class="grid gap-3 sm:grid-cols-2"
			use:enhance={toasted()}
		>
			<fieldset class="contents" disabled={!data.canAdvise}>
				<Field label="Service tier" for="pf-tier">
					<Select
						id="pf-tier"
						name="tierId"
						value={p.tierId ?? ''}
						options={[{ value: '', label: 'None' }, ...data.tiers]}
					/>
				</Field>
				<Field label="Business goals" for="pf-goals" class="sm:col-span-2">
					<textarea id="pf-goals" name="goals" rows="3" maxlength={10000} class={box}
						>{p.goals ?? ''}</textarea
					>
				</Field>
				<Field label="Priorities" for="pf-priorities" class="sm:col-span-2">
					<textarea id="pf-priorities" name="priorities" rows="3" maxlength={10000} class={box}
						>{p.priorities ?? ''}</textarea
					>
				</Field>
				<Field label="Notes" for="pf-notes" class="sm:col-span-2">
					<textarea id="pf-notes" name="notes" rows="2" maxlength={10000} class={box}
						>{p.notes ?? ''}</textarea
					>
				</Field>
			</fieldset>
			{#if data.canAdvise}<div class="sm:col-span-2"><Button type="submit">Save</Button></div>{/if}
		</form>
	</Card>
</div>
