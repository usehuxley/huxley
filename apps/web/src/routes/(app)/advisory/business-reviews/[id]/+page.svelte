<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import ReviewSections from '#lib/advisory/ReviewSections.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	// Drafts and proposals arrive from actions and fill the form.
	// svelte-ignore state_referenced_locally
	let summary = $state(data.review.summary ?? '');
	// svelte-ignore state_referenced_locally
	let points = $state(data.review.talkingPoints ?? '');
	let facts: string[] = $state([]);
	let slots: string[] = $state([]);
	let checked: string[] = $state([]);
	let r = $derived(data.review);
	let open = $derived(r.status === 'preparing' || r.status === 'ready');
	let edit = $derived(data.canAdvise && open);
	type Section = { kind: string; title: string; data: Record<string, unknown> };
	let sections = $derived((r.snapshot as { sections?: Section[] }).sections ?? []);
	let forDecision = $derived(
		(sections.find((s) => s.kind === 'recommendations')?.data.items ?? []) as {
			id: string;
			title: string;
		}[]
	);
	const STATUS: Record<string, string> = {
		preparing: 'Preparing',
		ready: 'Ready',
		delivered: 'Delivered',
		cancelled: 'Cancelled'
	};
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
	const local = (iso: string | null | undefined) => {
		if (!iso) return '';
		const d = new Date(iso);
		const pad = (x: number) => String(x).padStart(2, '0');
		return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
	};
	let meeting = $derived(local(data.review.meetingAt));
	let owners = $derived([
		...data.people.map((p) => ({ value: `user:${p.value}`, label: `${p.label} (us)` })),
		...data.contacts.map((c) => ({ value: `contact:${c.value}`, label: `${c.label} (client)` }))
	]);
</script>

<PageTitle title={`${r.title} · Business reviews`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a
				href={resolve('/(app)/advisory/clients/[id]', { id: r.orgId })}
				class="text-sm text-fg-muted hover:text-fg"
			>
				{r.orgName}
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{r.title}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>
					{r.templateName} · {r.periodStart} to {r.periodEnd}{#if r.assembledAt}
						· data from {new Date(r.assembledAt).toLocaleString()}{/if}
				</span>
				<Badge
					tone={r.status === 'ready' ? 'success' : r.status === 'preparing' ? 'info' : 'neutral'}
				>
					{STATUS[r.status]}
				</Badge>
			</p>
		</div>
		<div class="ml-auto flex flex-wrap gap-2">
			<a
				href={resolve('/(app)/advisory/business-reviews/[id]/present', { id: r.id })}
				class="inline-flex items-center rounded-control border border-border-strong px-3 py-2 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				Present
			</a>
			<a
				href={resolve('/(app)/advisory/business-reviews/[id]/pdf', { id: r.id })}
				class="inline-flex items-center rounded-control border border-border-strong px-3 py-2 text-sm font-medium text-fg hover:bg-surface-sunken"
			>
				PDF
			</a>
			{#if edit}
				<form method="POST" action="?/assemble" use:enhance={toasted()}>
					<Button type="submit">Refresh the Data</Button>
				</form>
				<form method="POST" action="?/ready" use:enhance={toasted()}>
					<input type="hidden" name="ready" value={r.status === 'ready' ? 'false' : 'true'} />
					<Button type="submit">{r.status === 'ready' ? 'Back to Preparing' : 'Mark Ready'}</Button>
				</form>
				<form method="POST" action="?/deliver" use:enhance={toasted()}>
					<Button type="submit" variant="primary">Deliver</Button>
				</form>
				<form method="POST" action="?/cancel" use:enhance={toasted()}>
					<Button type="submit" variant="ghost">Cancel</Button>
				</form>
			{/if}
		</div>
	</div>
	{#if r.status === 'delivered'}
		<p class="text-sm text-fg-muted">
			Delivered {new Date(r.deliveredAt ?? '').toLocaleString()}. It stays as it was then{r.shared
				? ', and the client can see it in the portal'
				: ''}.
		</p>
	{/if}

	<div class="grid gap-5 lg:grid-cols-[1fr_22rem]">
		<Card>
			<ReviewSections {sections} summary={r.summary} talkingPoints={r.talkingPoints} />
		</Card>

		<div class="flex flex-col gap-5">
			<Card title="Meeting and Summary">
				<form method="POST" action="?/save" class="flex flex-col gap-2" use:enhance={toasted()}>
					<fieldset class="contents" disabled={!data.canAdvise}>
						<Field label="Title" for="rv-title">
							<Input
								id="rv-title"
								name="title"
								required
								maxlength={200}
								value={r.title}
								disabled={!open}
							/>
						</Field>
						<div class="grid grid-cols-2 gap-2">
							<Field label="From" for="rv-from">
								<Input
									id="rv-from"
									name="periodStart"
									type="date"
									value={r.periodStart}
									disabled={!open}
								/>
							</Field>
							<Field label="To" for="rv-to">
								<Input
									id="rv-to"
									name="periodEnd"
									type="date"
									value={r.periodEnd}
									disabled={!open}
								/>
							</Field>
						</div>
						<Field label="Meeting" for="rv-meeting">
							<Input
								id="rv-meeting"
								name="meetingAt"
								type="datetime-local"
								bind:value={meeting}
								disabled={!open}
							/>
						</Field>
						<Field label="Where (room or link)" for="rv-location">
							<Input
								id="rv-location"
								name="location"
								maxlength={500}
								value={r.location ?? ''}
								disabled={!open}
							/>
						</Field>
						<Field label="Executive summary" for="rv-summary">
							<textarea
								id="rv-summary"
								name="summary"
								rows="5"
								maxlength={20000}
								class={box}
								disabled={!open}
								bind:value={summary}></textarea>
						</Field>
						<Field label="Talking points (staff only)" for="rv-points">
							<textarea
								id="rv-points"
								name="talkingPoints"
								rows="3"
								maxlength={20000}
								class={box}
								disabled={!open}
								bind:value={points}></textarea>
						</Field>
						<Field label="Meeting notes (staff only)" for="rv-notes">
							<textarea id="rv-notes" name="notes" rows="4" maxlength={50000} class={box}
								>{r.notes ?? ''}</textarea
							>
						</Field>
						<input type="hidden" name="ownerId" value={r.ownerId ?? ''} />
						<input type="hidden" name="dueOn" value={r.dueOn ?? ''} />
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" name="shared" checked={r.shared} /> Show it to the client in the
							portal once delivered
						</label>
						{#if data.canAdvise}<div><Button type="submit">Save</Button></div>{/if}
					</fieldset>
				</form>
			</Card>

			{#if edit}
				<Card title="Help Preparing">
					<div class="flex flex-col gap-3">
						<form
							method="POST"
							action="?/draftSummary"
							use:enhance={toasted((d) => {
								summary = typeof d.summary === 'string' ? d.summary : '';
								points = typeof d.talkingPoints === 'string' ? d.talkingPoints : '';
								facts = (d.facts as string[] | undefined) ?? [];
							})}
						>
							<Button type="submit">Draft the Summary with AI</Button>
							<p class="mt-1 text-xs text-fg-subtle">
								From this review's data, citing it as [1], [2]…. Nothing is saved until you save.
							</p>
						</form>
						{#if facts.length > 0}
							<details>
								<summary class="cursor-pointer text-xs text-fg-muted">What [n] refers to</summary>
								<ol class="mt-1 list-none text-xs text-fg-muted" aria-label="Cited facts">
									{#each facts as f, k (k)}<li>{f}</li>{/each}
								</ol>
							</details>
						{/if}
						<form
							method="POST"
							action="?/proposeTimes"
							class="flex items-end gap-2"
							use:enhance={toasted((d) => {
								slots = (d.slots as string[] | undefined) ?? [];
								checked = (d.checked as string[] | undefined) ?? [];
							})}
						>
							<Field label="Meeting length (minutes)" for="pt-minutes">
								<Input id="pt-minutes" name="minutes" type="number" min="15" max="480" value="60" />
							</Field>
							<Button type="submit">Propose Times</Button>
						</form>
						{#if slots.length > 0}
							<div>
								<p class="text-xs text-fg-subtle">
									Everyone free: {checked.join(', ')}. Pick one, then save.
								</p>
								<ul class="mt-1 flex flex-wrap gap-2" aria-label="Proposed times">
									{#each slots as s (s)}
										<li>
											<Button size="sm" onclick={() => (meeting = local(s))}>
												{new Date(s).toLocaleString(undefined, {
													weekday: 'short',
													month: 'short',
													day: 'numeric',
													hour: 'numeric',
													minute: '2-digit'
												})}
											</Button>
										</li>
									{/each}
								</ul>
							</div>
						{/if}
					</div>
				</Card>
			{/if}

			<Card title="Attendees">
				<ul class="mb-2 divide-y divide-border text-sm" aria-label="Attendees">
					{#each r.attendees as a (a.id)}
						<li class="flex items-center gap-2 py-1.5">
							<span class="flex-1 text-fg">{a.name}{a.staff ? '' : ' (client)'}</span>
							{#if data.canAdvise}
								<form method="POST" action="?/attendance" use:enhance={toasted()}>
									<input type="hidden" name="id" value={a.id} />
									<label class="sr-only" for="att-{a.id}">Attended</label>
									<select
										id="att-{a.id}"
										name="attended"
										class="rounded-control border border-border-strong bg-surface px-2 py-1 text-xs text-fg"
										onchange={(e) => e.currentTarget.form?.requestSubmit()}
									>
										<option value="" selected={a.attended == null}>Invited</option>
										<option value="yes" selected={a.attended === true}>Came</option>
										<option value="no" selected={a.attended === false}>Didn't come</option>
										<option value="remove">Remove</option>
									</select>
								</form>
							{/if}
						</li>
					{:else}
						<li class="py-1.5 text-fg-muted">Nobody yet.</li>
					{/each}
				</ul>
				{#if data.canAdvise}
					<form
						method="POST"
						action="?/attendee"
						class="flex items-end gap-2"
						use:enhance={toasted()}
					>
						<Field label="Add" for="att-who" class="flex-1">
							<Select id="att-who" name="who" options={owners} />
						</Field>
						<Button type="submit">Add</Button>
					</form>
				{/if}
			</Card>

			{#if edit && forDecision.length > 0}
				<Card title="Decisions" description="Record what the client decides in the meeting.">
					<ul class="divide-y divide-border" aria-label="Decisions">
						{#each forDecision as rec (rec.id)}
							<li class="py-2">
								<p class="text-sm font-medium text-fg">{rec.title}</p>
								<form
									method="POST"
									action="?/decide"
									class="mt-1 flex flex-wrap items-end gap-2"
									use:enhance={toasted(() => {})}
								>
									<input type="hidden" name="recommendationId" value={rec.id} />
									<Field label="Who decided" for="who-{rec.id}">
										<Input id="who-{rec.id}" name="onBehalfOf" maxlength={200} />
									</Field>
									<Button type="submit" name="decision" value="approve" size="sm" variant="primary">
										Approve
									</Button>
									<Button type="submit" name="decision" value="defer" size="sm">Defer</Button>
									<Button type="submit" name="decision" value="decline" size="sm" variant="ghost">
										Decline
									</Button>
								</form>
							</li>
						{/each}
					</ul>
					<p class="mt-2 text-xs text-fg-subtle">
						Refresh the data to update the section after deciding.
					</p>
				</Card>
			{/if}

			<Card title="Action Items">
				<ul class="mb-2 divide-y divide-border text-sm" aria-label="Action items">
					{#each r.actionItems as a (a.id)}
						<li class="flex items-center gap-2 py-1.5">
							<span
								class="flex-1 text-fg {a.status !== 'open' ? 'text-fg-muted line-through' : ''}"
							>
								{a.title}
								<span class="block text-xs text-fg-subtle">
									{a.side === 'msp' ? 'Us' : 'Client'}{#if a.ownerName}
										· {a.ownerName}{/if}{#if a.dueOn}
										· by {a.dueOn}{/if}{#if a.reviewId !== r.id}
										· from {a.reviewTitle ?? 'before'}{/if}
								</span>
							</span>
							{#if a.overdue}<Badge tone="danger">Overdue</Badge>{/if}
							{#if data.canAdvise && a.status === 'open'}
								<form method="POST" action="?/actionStatus" use:enhance={toasted()}>
									<input type="hidden" name="id" value={a.id} />
									<input type="hidden" name="status" value="done" />
									<Button type="submit" size="sm">Done</Button>
								</form>
							{/if}
						</li>
					{:else}
						<li class="py-1.5 text-fg-muted">None.</li>
					{/each}
				</ul>
				{#if data.canAdvise}
					<form method="POST" action="?/action" class="flex flex-col gap-2" use:enhance={toasted()}>
						<input type="hidden" name="orgId" value={r.orgId} />
						<Field label="Action" for="ai-title">
							<Input id="ai-title" name="title" required maxlength={300} />
						</Field>
						<div class="grid grid-cols-2 gap-2">
							<Field label="Who" for="ai-owner">
								<Select id="ai-owner" name="owner" value={`user:${data.me}`} options={owners} />
							</Field>
							<Field label="By" for="ai-due"><Input id="ai-due" name="dueOn" type="date" /></Field>
						</div>
						<div><Button type="submit">Add</Button></div>
					</form>
				{/if}
			</Card>
		</div>
	</div>
</div>
