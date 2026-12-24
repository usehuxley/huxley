<!-- What's been done and what's to do on a deal or lead: tasks, calls,
     meetings, notes, and emails logged from a sales mailbox. -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { CalendarDays, CheckSquare, Mail, Phone, StickyNote } from '@lucide/svelte';
	import { Badge, Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type Activity = components['schemas']['SalesActivity'];
	let {
		activities,
		people,
		canWrite
	}: {
		activities: Activity[];
		people: { value: string; label: string }[];
		canWrite: boolean;
	} = $props();

	let kind = $state('task');
	let adding = $state(false);
	// A meeting goes on its owner's calendar (sc-255): its start and end
	// go as instants in this browser's time zone.
	let when = $state('');
	let ends = $state('');
	let editing = $state<string | null>(null);
	const upcoming = (a: Activity) =>
		a.kind === 'meeting' && !a.doneAt && !!a.startsAt && Date.parse(a.startsAt) > Date.now();
	let open = $derived(activities.filter((a) => a.kind === 'task' && !a.doneAt));
	let meetings = $derived(
		activities
			.filter(upcoming)
			.toSorted((a, b) => Date.parse(a.startsAt ?? '') - Date.parse(b.startsAt ?? ''))
	);
	let past = $derived(activities.filter((a) => !(a.kind === 'task' && !a.doneAt) && !upcoming(a)));
	/** A `datetime-local` value as an instant, here (empty if not one). */
	const iso = (local: string) => {
		const d = new Date(local);
		return local && !Number.isNaN(d.getTime()) ? d.toISOString() : '';
	};
	/** An instant as a `datetime-local` value, here. */
	const local = (at: string | null | undefined) => {
		if (!at) return '';
		const d = new Date(at);
		const pad = (n: number) => String(n).padStart(2, '0');
		return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
	};
	/** An hour after `start` (a `datetime-local` value), for a new meeting's end. */
	const hourAfter = (start: string) => {
		const d = new Date(start);
		return Number.isNaN(d.getTime()) ? '' : local(new Date(d.getTime() + 3_600_000).toISOString());
	};
	const clock = (v: string) =>
		new Date(v).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
	const KINDS = [
		{ value: 'task', label: 'Task' },
		{ value: 'call', label: 'Call' },
		{ value: 'meeting', label: 'Meeting' },
		{ value: 'note', label: 'Note' }
	];
	const ICONS = {
		task: CheckSquare,
		call: Phone,
		meeting: CalendarDays,
		note: StickyNote,
		email: Mail
	};
	const whenAt = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : '');
	const overdue = (a: Activity) => !!a.dueAt && Date.parse(a.dueAt) < Date.now();

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: result.type === 'success' });
			const said = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (said as { message?: string } | undefined)?.message;
			if (result.type === 'success') {
				toast.push({ title: message ?? 'Done.', tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				toast.push({ title: message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
	const field =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

{#snippet item(a: Activity)}
	{@const Icon = ICONS[a.kind]}
	<li class="flex gap-3 py-2.5">
		<span class="mt-0.5 text-fg-subtle"><Icon size={15} aria-hidden="true" /></span>
		<div class="min-w-0 flex-1">
			<p class="flex flex-wrap items-center gap-2 text-sm">
				<span class="font-semibold text-fg">{a.subject}</span>
				{#if a.kind === 'email'}<Badge>{a.direction === 'in' ? 'From them' : 'To them'}</Badge>{/if}
				{#if a.outcome}<Badge>{a.outcome}</Badge>{/if}
				{#if a.kind === 'task' && !a.doneAt && overdue(a)}<Badge tone="danger">Overdue</Badge>{/if}
			</p>
			<p class="text-xs text-fg-subtle">
				{#if a.kind === 'task'}
					{a.ownerName ? `For ${a.ownerName}` : ''}{a.dueAt ? ` · due ${whenAt(a.dueAt)}` : ''}
				{:else if a.kind === 'meeting'}
					{whenAt(a.startsAt)}{a.endsAt ? `–${clock(a.endsAt)}` : ''}{a.ownerName
						? ` · ${a.ownerName}`
						: ''}{a.location ? ` · ${a.location}` : ''}
				{:else}
					{a.createdByName ?? a.contactName ?? ''} · {whenAt(a.createdAt)}
				{/if}
				{#if a.durationMinutes}· {a.durationMinutes} min{/if}
				{#if a.contactName && a.kind !== 'email'}· with {a.contactName}{/if}
				{#if a.kind === 'email' && a.contactName}· {a.contactName}{/if}
			</p>
			{#if a.body}
				<p class="mt-1 line-clamp-4 text-sm whitespace-pre-wrap text-fg-muted">{a.body}</p>
			{/if}
		</div>
		{#if canWrite && a.kind === 'task'}
			<form method="POST" action="?/completeActivity" use:enhance={done()}>
				<input type="hidden" name="activityId" value={a.id} />
				<input type="hidden" name="done" value={a.doneAt ? 'no' : 'yes'} />
				<Button type="submit" size="sm" variant="ghost">{a.doneAt ? 'Reopen' : 'Done'}</Button>
			</form>
		{:else if canWrite && a.kind === 'meeting' && editing !== a.id}
			<Button size="sm" variant="ghost" onclick={() => (editing = a.id)}>Change</Button>
		{/if}
	</li>
	{#if editing === a.id}
		{@render meetingForm(a)}
	{/if}
{/snippet}

{#snippet meetingForm(a: Activity)}
	{@const start = local(a.startsAt)}
	<li class="pb-3">
		<form
			method="POST"
			action="?/updateMeeting"
			class="flex flex-col gap-3 rounded-control border border-border p-3"
			aria-label="Change {a.subject}"
			use:enhance={(input) => {
				for (const name of ['when', 'ends']) {
					const value = input.formData.get(name);
					input.formData.set(`${name}Iso`, iso(typeof value === 'string' ? value : ''));
				}
				return done(() => (editing = null))(input);
			}}
		>
			<input type="hidden" name="activityId" value={a.id} />
			<Field label="What" for="meeting-subject-{a.id}">
				<Input
					id="meeting-subject-{a.id}"
					name="subject"
					value={a.subject}
					required
					maxlength={300}
				/>
			</Field>
			<div class="grid gap-3 sm:grid-cols-2">
				<Field label="Starts" for="meeting-when-{a.id}">
					<Input
						id="meeting-when-{a.id}"
						name="when"
						type="datetime-local"
						value={start}
						required
					/>
				</Field>
				<Field label="Ends" for="meeting-ends-{a.id}">
					<Input
						id="meeting-ends-{a.id}"
						name="ends"
						type="datetime-local"
						value={local(a.endsAt) || hourAfter(start)}
					/>
				</Field>
				<Field label="For" for="meeting-owner-{a.id}">
					<Select
						id="meeting-owner-{a.id}"
						name="ownerId"
						value={a.ownerId ?? ''}
						options={people.some((p) => p.value === a.ownerId)
							? people
							: [{ value: a.ownerId ?? '', label: a.ownerName ?? 'Me' }, ...people]}
					/>
				</Field>
				<Field label="Where" for="meeting-location-{a.id}">
					<Input
						id="meeting-location-{a.id}"
						name="location"
						value={a.location ?? ''}
						maxlength={300}
					/>
				</Field>
			</div>
			<div class="flex flex-wrap gap-2">
				<Button type="submit" size="sm" variant="primary">Save</Button>
				<Button size="sm" variant="ghost" onclick={() => (editing = null)}>Cancel</Button>
				<Button
					type="submit"
					size="sm"
					variant="danger"
					class="ml-auto"
					formaction="?/deleteActivity"
					formnovalidate
				>
					Delete Meeting
				</Button>
			</div>
		</form>
	</li>
{/snippet}

<Card title="Activity">
	{#snippet actions()}
		{#if canWrite && !adding}
			<Button size="sm" onclick={() => (adding = true)}>Log or Plan Something</Button>
		{/if}
	{/snippet}
	<div class="flex flex-col gap-4">
		{#if adding}
			<form
				method="POST"
				action="?/addActivity"
				class="flex flex-col gap-3 rounded-control border border-border p-3"
				use:enhance={(input) => {
					input.formData.set('whenIso', iso(when));
					input.formData.set('endsIso', iso(ends));
					return done(() => {
						adding = false;
						when = '';
						ends = '';
					})(input);
				}}
			>
				<div class="grid gap-3 sm:grid-cols-[9rem_minmax(0,1fr)]">
					<Field label="Kind" for="activity-kind">
						<Select id="activity-kind" name="kind" bind:value={kind} options={KINDS} />
					</Field>
					<Field label={kind === 'note' ? 'Note' : 'What'} for="activity-subject">
						<Input id="activity-subject" name="subject" required maxlength={300} />
					</Field>
				</div>
				{#if kind === 'task' || kind === 'meeting'}
					<div class="grid gap-3 sm:grid-cols-2">
						<Field label={kind === 'task' ? 'Due' : 'Starts'} for="activity-when">
							<Input
								id="activity-when"
								name="when"
								type="datetime-local"
								bind:value={when}
								onchange={() => {
									if (kind === 'meeting' && (!ends || ends <= when)) ends = hourAfter(when);
								}}
								required={kind === 'meeting'}
							/>
						</Field>
						{#if kind === 'meeting'}
							<Field label="Ends" for="activity-ends">
								<Input id="activity-ends" name="ends" type="datetime-local" bind:value={ends} />
							</Field>
						{/if}
						{#if kind === 'task' || kind === 'meeting'}
							<Field label="For" for="activity-owner">
								<Select
									id="activity-owner"
									name="ownerId"
									options={[{ value: '', label: 'Me' }, ...people]}
								/>
							</Field>
						{/if}
						{#if kind === 'meeting'}
							<Field label="Where" for="activity-location">
								<Input id="activity-location" name="location" maxlength={300} />
							</Field>
							<label class="flex items-end gap-2 pb-2 text-sm text-fg">
								<input type="checkbox" name="held" /> It's happened
							</label>
						{/if}
					</div>
					{#if kind === 'meeting'}
						<p class="text-xs text-fg-subtle">
							It goes on their calendar, and on the dispatch board.
						</p>
					{/if}
				{:else if kind === 'call'}
					<div class="grid gap-3 sm:grid-cols-2">
						<Field label="Minutes" for="activity-duration">
							<Input
								id="activity-duration"
								name="durationMinutes"
								type="number"
								min={0}
								max={1440}
							/>
						</Field>
						<Field label="How it went" for="activity-outcome">
							<Select
								id="activity-outcome"
								name="outcome"
								options={[
									{ value: 'connected', label: 'Connected' },
									{ value: 'voicemail', label: 'Left a voicemail' },
									{ value: 'no answer', label: 'No answer' }
								]}
							/>
						</Field>
					</div>
				{/if}
				<Field label="Details" for="activity-body">
					<textarea id="activity-body" name="body" rows="3" maxlength="20000" class={field}
					></textarea>
				</Field>
				<div class="flex gap-2">
					<Button type="submit" size="sm" variant="primary">Add</Button>
					<Button size="sm" variant="ghost" onclick={() => (adding = false)}>Cancel</Button>
				</div>
			</form>
		{/if}
		{#if open.length > 0}
			<div>
				<p class="text-xs font-bold text-fg-subtle">To do</p>
				<ul class="divide-y divide-border" aria-label="Open tasks">
					{#each open as a (a.id)}{@render item(a)}{/each}
				</ul>
			</div>
		{/if}
		{#if meetings.length > 0}
			<div>
				<p class="text-xs font-bold text-fg-subtle">Coming up</p>
				<ul class="divide-y divide-border" aria-label="Upcoming meetings">
					{#each meetings as a (a.id)}{@render item(a)}{/each}
				</ul>
			</div>
		{/if}
		{#if past.length > 0}
			<ul class="divide-y divide-border" aria-label="Activity history">
				{#each past as a (a.id)}{@render item(a)}{/each}
			</ul>
		{:else if open.length === 0 && meetings.length === 0 && !adding}
			<p class="text-sm text-fg-muted">
				Nothing yet. Log calls, meetings and notes, or plan the next step.
			</p>
		{/if}
	</div>
</Card>
