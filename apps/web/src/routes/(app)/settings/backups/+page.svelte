<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, toast } from '@usehuxley/ui';
	import { Archive } from '@lucide/svelte';
	import { scheduleOf, type Frequency } from './schedule.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let b = $derived(data.backup);
	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
	const when = (v?: string | null) => (v ? new Date(v).toLocaleString() : '');
	const size = (n?: number | null) => {
		if (!n) return '0 B';
		const units = ['B', 'KB', 'MB', 'GB', 'TB'];
		let v = n;
		let i = 0;
		while (v >= 1024 && i < units.length - 1) {
			v /= 1024;
			i += 1;
		}
		return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
	};
	const tone = (status: string) =>
		status === 'succeeded'
			? 'success'
			: status === 'failed'
				? 'danger'
				: status === 'running'
					? 'info'
					: 'neutral';
	const days = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];

	// The form's own state, seeded from what's saved.
	// svelte-ignore state_referenced_locally
	let integrationId = $state(data.backup?.settings.integrationId ?? '');
	// svelte-ignore state_referenced_locally
	let start = scheduleOf(data.backup?.settings.schedule ?? '0 2 * * *');
	let frequency = $state<Frequency>(start.frequency);
	let destination = $derived(b?.destinations.find((d) => d.integrationId === integrationId));
	const select =
		'rounded-control border border-border bg-surface px-2 py-1.5 text-sm text-fg w-full';
</script>

<PageTitle title="Backups · Settings" />

{#if b}
	<div class="flex flex-col gap-6">
		<Card
			title="Backups"
			description="Back up the database and stored files on a schedule, encrypted on this server to your public keys before they're uploaded to a bucket. Restoring needs the matching private key, which Huxley never has."
		>
			{#if b.destinations.length === 0}
				<EmptyState
					title="No Storage Integration Yet"
					description="Backups go to an S3 bucket or an Azure blob container. Add a storage integration with its connection to the root organization, then choose it here."
				>
					{#snippet icon()}<Archive size={20} />{/snippet}
					{#snippet actions()}
						<Button href={resolve('/(app)/integrations')}>Go to Integrations</Button>
					{/snippet}
				</EmptyState>
			{/if}
			<form
				method="POST"
				action="?/save"
				class="grid max-w-3xl gap-4 sm:grid-cols-2"
				use:enhance={said}
				aria-label="Backup settings"
			>
				<label class="flex items-center gap-2 text-sm sm:col-span-2">
					<input type="checkbox" name="enabled" checked={b.settings.enabled} />
					Back Up on Schedule
				</label>
				<Field label="Storage" for="backup-integration">
					<select
						id="backup-integration"
						name="integrationId"
						class={select}
						bind:value={integrationId}
					>
						<option value="">Choose…</option>
						{#each b.destinations as d (d.integrationId)}
							<option value={d.integrationId}>{d.name}</option>
						{/each}
					</select>
				</Field>
				<Field label="Connection" for="backup-connection">
					<select id="backup-connection" name="connectionId" class={select}>
						{#each destination?.connections ?? [] as c (c.id)}
							<option value={c.id} selected={c.id === b.settings.connectionId}>{c.name}</option>
						{/each}
					</select>
				</Field>
				<Field
					label="Bucket"
					for="backup-bucket"
					hint={destination?.defaultBucket
						? `Empty: ${destination.defaultBucket}`
						: 'The bucket or container'}
				>
					<Input id="backup-bucket" name="bucket" value={b.settings.bucket ?? ''} />
				</Field>
				<Field label="Folder" for="backup-prefix" hint="Key prefix, such as huxley-backups/">
					<Input id="backup-prefix" name="prefix" value={b.settings.prefix} />
				</Field>
				<div class="sm:col-span-2">
					<Field
						label="Public Keys"
						for="backup-recipients"
						hint="One age public key a line (age1pq1… or age1…). Make a pair with huxley backup keygen or age-keygen -pq, and keep the private key offline."
					>
						<textarea
							id="backup-recipients"
							name="recipients"
							rows="3"
							class="{select} font-mono text-xs"
							spellcheck="false">{(b.settings.recipients ?? []).join('\n')}</textarea
						>
					</Field>
				</div>
				<label class="flex items-center gap-2 text-sm sm:col-span-2">
					<input type="checkbox" name="includeFiles" checked={b.settings.includeFiles} />
					Include Stored Files (attachments, receipts, inbound email, large workflow data)
				</label>
				<Field label="Schedule" for="backup-frequency">
					<select id="backup-frequency" name="frequency" class={select} bind:value={frequency}>
						<option value="daily">Daily</option>
						<option value="weekly">Weekly</option>
						<option value="custom">Custom (Cron)</option>
					</select>
				</Field>
				{#if frequency === 'custom'}
					<Field label="Cron" for="backup-cron" hint="Minute, hour, day, month, weekday">
						<Input id="backup-cron" name="cron" value={start.cron} />
					</Field>
				{:else}
					<div class="flex gap-2">
						{#if frequency === 'weekly'}
							<Field label="Day" for="backup-weekday">
								<select id="backup-weekday" name="weekday" class={select}>
									{#each days as day, i (day)}
										<option value={String(i)} selected={String(i) === start.weekday}>{day}</option>
									{/each}
								</select>
							</Field>
						{/if}
						<Field label="Time" for="backup-time">
							<Input id="backup-time" name="time" type="time" value={start.time} />
						</Field>
					</div>
				{/if}
				<Field label="Time Zone" for="backup-timezone">
					<Input id="backup-timezone" name="timezone" value={b.settings.timezone} />
				</Field>
				<div class="flex gap-2">
					<Field label="Keep Backups" for="backup-keep" hint="The newest this many">
						<Input
							id="backup-keep"
							name="keepCount"
							type="number"
							min={1}
							max={1000}
							value={b.settings.keepCount}
						/>
					</Field>
					<Field label="Delete After (Days)" for="backup-days" hint="Empty: no age limit">
						<Input
							id="backup-days"
							name="keepDays"
							type="number"
							min={1}
							max={3650}
							value={b.settings.keepDays ?? ''}
						/>
					</Field>
				</div>
				<div class="sm:col-span-2"><Button type="submit" variant="primary">Save</Button></div>
			</form>
		</Card>

		<Card title="Status">
			<div class="flex flex-wrap items-start justify-between gap-3 text-sm">
				<ul class="flex flex-col gap-1 text-fg-muted" aria-label="Backup status">
					<li>
						{#if b.active}
							<Badge tone="info">{b.active.status === 'running' ? 'Running' : 'Queued'}</Badge>
							since {when(b.active.startedAt ?? b.active.queuedAt)}
						{:else if b.settings.enabled && b.nextRunAt}
							Next backup {when(b.nextRunAt)}.
						{:else}
							Scheduled backups are off.
						{/if}
					</li>
					<li>
						{#if b.lastSuccess}
							Last backup {when(b.lastSuccess.finishedAt)}: {size(b.lastSuccess.sizeBytes)},
							<span class="font-mono text-xs">{b.lastSuccess.objectKey}</span>
						{:else}
							No backup has finished yet.
						{/if}
					</li>
					{#if b.lastFailure && (!b.lastSuccess || (b.lastFailure.finishedAt ?? '') > (b.lastSuccess.finishedAt ?? ''))}
						<li class="text-danger-fg">
							The last attempt failed {when(b.lastFailure.finishedAt)}: {b.lastFailure.error}
						</li>
					{/if}
				</ul>
				<form method="POST" action="?/run" use:enhance={said}>
					<Button type="submit" disabled={!!b.active}>Back Up Now</Button>
				</form>
			</div>
		</Card>

		<Card title="History">
			{#if data.runs.length === 0}
				<p class="text-sm text-fg-muted">None yet.</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Backup history">
					{#each data.runs as run (run.id)}
						<li class="flex flex-wrap items-center justify-between gap-2 py-2">
							<span>
								<Badge tone={tone(run.status)}>{run.status}</Badge>
								<span class="ml-1">{run.trigger === 'manual' ? 'Back Up Now' : 'Schedule'}</span>
								{#if run.status === 'succeeded'}
									<span class="text-xs text-fg-muted">
										{size(run.sizeBytes)} · {run.tables} tables · {run.rows?.toLocaleString()} rows ·
										{run.files} files{run.pruned ? ` · ${run.pruned} old deleted` : ''}
									</span>
								{:else if run.error}
									<span class="text-xs text-danger-fg">{run.error}</span>
								{/if}
							</span>
							<span class="text-xs text-fg-muted">{when(run.finishedAt ?? run.queuedAt)}</span>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	</div>
{/if}
