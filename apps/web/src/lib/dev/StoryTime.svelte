<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Input, Select } from '@usehuxley/ui';
	import { Clock, X } from '@lucide/svelte';
	import { formatDuration } from '#lib/tickets/duration.ts';
	import { done } from './submit.ts';

	type Props = {
		time: {
			id: string;
			userId: string;
			userName: string;
			workTypeName: string;
			workedOn: string;
			minutes: number;
			billable: boolean;
			notes: string;
		}[];
		workTypes: { id: string; name: string }[];
		userId: string;
		canWrite: boolean;
		/** Time on it can be billed. */
		billable: boolean;
	};
	let { time, workTypes, userId, canWrite, billable }: Props = $props();
	let total = $derived(time.reduce((n, t) => n + t.minutes, 0));
	let billed = $derived(time.filter((t) => t.billable).reduce((n, t) => n + t.minutes, 0));
	const day = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
	const today = new Date().toISOString().slice(0, 10);
</script>

<section class="flex flex-col gap-2" aria-label="Time">
	<h2 class="flex items-center gap-2 text-sm font-semibold text-fg">
		<Clock size={14} /> Time
		{#if total}
			<span class="font-normal text-fg-muted">
				{formatDuration(total)}{#if billable}, {formatDuration(billed)} billable{/if}
			</span>
		{/if}
	</h2>
	{#if time.length}
		<ul class="flex flex-col gap-1.5">
			{#each time as entry (entry.id)}
				<li class="group flex flex-wrap items-center gap-x-3 gap-y-0.5 text-sm">
					<span class="w-14 font-medium text-fg tabular-nums">{formatDuration(entry.minutes)}</span>
					<span class="text-fg">{entry.userName}</span>
					<span class="text-xs text-fg-muted">
						{entry.workTypeName} · {day.format(
							new Date(`${entry.workedOn}T00:00`)
						)}{#if entry.billable}
							· billable{/if}
					</span>
					{#if entry.userId === userId && canWrite}
						<form
							method="POST"
							action="?/deleteTime"
							use:enhance={done('Time deleted.')}
							class="ml-auto"
						>
							<input type="hidden" name="id" value={entry.id} />
							<button
								class="grid size-6 place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 hover:text-danger focus:opacity-100"
								aria-label="Delete {formatDuration(entry.minutes)} on {entry.workedOn}"
							>
								<X size={13} />
							</button>
						</form>
					{/if}
					{#if entry.notes}<span class="w-full pl-17 text-xs text-fg-muted">
							{entry.notes}
						</span>{/if}
				</li>
			{/each}
		</ul>
	{/if}
	{#if canWrite && workTypes.length}
		<form
			method="POST"
			action="?/logTime"
			data-reset
			use:enhance={done('Time logged.')}
			class="grid gap-2 sm:grid-cols-[6rem_1fr_9.5rem_auto]"
		>
			<Input name="duration" aria-label="How long" placeholder="1h30m" required />
			<Select
				name="workTypeId"
				aria-label="Work type"
				options={workTypes.map((w) => ({ value: w.id, label: w.name }))}
			/>
			<Input name="workedOn" type="date" aria-label="Day" defaultValue={today} max={today} />
			<Button type="submit" size="sm">Log Time</Button>
			<div class="sm:col-span-4">
				<Input
					name="notes"
					aria-label="Time notes"
					placeholder="What was done (optional)"
					maxlength={4000}
				/>
			</div>
		</form>
	{/if}
</section>
