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
	type Row = {
		n: number;
		id: string;
		integrationId: string;
		connectionId: string;
		bucket: string;
		prefix: string;
	};
	let counter = 0;
	const row = (d?: Partial<Row>): Row => ({
		n: counter++,
		id: d?.id ?? '',
		integrationId: d?.integrationId ?? '',
		connectionId: d?.connectionId ?? '',
		bucket: d?.bucket ?? '',
		prefix: d?.prefix ?? 'huxley-backups/'
	});
	// svelte-ignore state_referenced_locally
	let rows = $state<Row[]>(
		(data.backup?.settings.destinations ?? []).map((d) =>
			row({
				id: d.id ?? '',
				integrationId: d.integrationId,
				connectionId: d.connectionId,
				bucket: d.bucket ?? '',
				prefix: d.prefix
			})
		)
	);
	// svelte-ignore state_referenced_locally
	if (rows.length === 0) rows.push(row());
	const choiceOf = (integrationId: string) =>
		b?.choices.find((c) => c.integrationId === integrationId);
	// svelte-ignore state_referenced_locally
	let start = scheduleOf(data.backup?.settings.schedule ?? '0 2 * * *');
	let frequency = $state<Frequency>(start.frequency);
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
			{#if b.choices.length === 0}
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
				<fieldset class="flex flex-col gap-3 sm:col-span-2">
					<legend class="mb-1 text-sm font-medium text-fg">Destinations</legend>
					<p class="text-xs text-fg-muted">
						Each backup is uploaded to every destination at once. One that fails doesn't stop the
						others, but the backup counts as failed and you're told.
					</p>
					{#each rows as r, i (r.n)}
						{@const choice = choiceOf(r.integrationId)}
						<div
							role="group"
							aria-label="Destination {i + 1}"
							class="grid gap-3 rounded-control border border-border p-3 sm:grid-cols-2"
						>
							<input type="hidden" name="destination-{r.n}-id" value={r.id} />
							<Field label="Storage" for="destination-{r.n}-integration">
								<select
									id="destination-{r.n}-integration"
									name="destination-{r.n}-integrationId"
									class={select}
									bind:value={r.integrationId}
									onchange={() =>
										(r.connectionId = choiceOf(r.integrationId)?.connections[0]?.id ?? '')}
								>
									<option value="">Choose…</option>
									{#each b.choices as c (c.integrationId)}
										<option value={c.integrationId}>{c.name}</option>
									{/each}
								</select>
							</Field>
							<Field label="Connection" for="destination-{r.n}-connection">
								<select
									id="destination-{r.n}-connection"
									name="destination-{r.n}-connectionId"
									class={select}
									bind:value={r.connectionId}
								>
									{#each choice?.connections ?? [] as c (c.id)}
										<option value={c.id}>{c.name}</option>
									{/each}
								</select>
							</Field>
							<Field
								label="Bucket"
								for="destination-{r.n}-bucket"
								hint={choice?.defaultBucket
									? `Empty: ${choice.defaultBucket}`
									: 'The bucket or container'}
							>
								<Input
									id="destination-{r.n}-bucket"
									name="destination-{r.n}-bucket"
									bind:value={r.bucket}
								/>
							</Field>
							<Field
								label="Folder"
								for="destination-{r.n}-prefix"
								hint="Key prefix, such as huxley-backups/"
							>
								<Input
									id="destination-{r.n}-prefix"
									name="destination-{r.n}-prefix"
									bind:value={r.prefix}
								/>
							</Field>
							{#if rows.length > 1}
								<div class="sm:col-span-2">
									<Button
										type="button"
										variant="secondary"
										onclick={() => (rows = rows.filter((x) => x.n !== r.n))}
									>
										Remove Destination
									</Button>
								</div>
							{/if}
						</div>
					{/each}
					{#if rows.length < 5}
						<div>
							<Button type="button" variant="secondary" onclick={() => rows.push(row())}>
								Add Destination
							</Button>
						</div>
					{/if}
				</fieldset>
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
				<div class="sm:col-span-2">
					<Field
						label="All Files Every"
						for="backup-full-every"
						hint="Backups. Those between upload only the files changed since the backup before; restoring one reads the earlier ones back to the last with all files. 1: every backup has them all."
					>
						<Input
							id="backup-full-every"
							name="fullEvery"
							type="number"
							min={1}
							max={100}
							value={b.settings.fullEvery}
						/>
					</Field>
				</div>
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
				<fieldset class="flex flex-col gap-2 sm:col-span-2">
					<legend class="mb-1 text-sm font-medium text-fg">Encryption Keys</legend>
					<label class="flex items-center gap-2 text-sm">
						<input type="checkbox" name="includeKeys" checked={b.settings.includeKeys} />
						Include Encryption Keys
					</label>
					<p class="text-xs text-fg-muted">
						Off: restoring needs this instance's key-encryption key too, kept apart from the
						backups. On: each backup carries every data key, encrypted to the public keys above, so
						it restores with any key-encryption key, for example after losing this one.
						<strong class="text-fg">
							Whoever holds one of the private keys can then read every secret in the backups
						</strong>
						(connection credentials, vault entries), with nothing else. Turning it on or off is audited.
					</p>
				</fieldset>
				<fieldset class="flex flex-col gap-2 sm:col-span-2">
					<legend class="mb-1 text-sm font-medium text-fg">Test Restores</legend>
					<label class="flex items-center gap-2 text-sm">
						<input type="checkbox" name="testRestores" checked={b.settings.testRestores} />
						Test Restore on a Schedule
					</label>
					<p class="text-xs text-fg-muted">
						Downloads the newest backup, restores it into a new scratch database on the same
						PostgreSQL server (never the live one), checks it, and drops it. If it fails, you're
						told as for a failed backup. To decrypt it, Huxley makes a key of its own and adds it to
						the backups' public keys, sealed with this instance's key-encryption key: anyone with
						the database and that key could read the backups, as they could the live data. The
						database user needs permission to create databases.
					</p>
					<Field
						label="Test Schedule (Cron)"
						for="backup-test-schedule"
						hint="Five fields, in the time zone above. 0 4 * * 0: Sundays at 04:00"
					>
						<Input id="backup-test-schedule" name="testSchedule" value={b.settings.testSchedule} />
					</Field>
				</fieldset>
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
							Last backup {when(b.lastSuccess.finishedAt)} ({b.lastSuccess.kind === 'incremental'
								? 'changed files'
								: 'all files'}): {size(b.lastSuccess.sizeBytes)},
							<span class="font-mono text-xs">{b.lastSuccess.fileName}</span>
							to {b.lastSuccess.uploads.length}
							{b.lastSuccess.uploads.length === 1 ? 'destination' : 'destinations'}
						{:else}
							No backup has finished yet.
						{/if}
					</li>
					{#if b.lastFailure && (!b.lastSuccess || (b.lastFailure.finishedAt ?? '') > (b.lastSuccess.finishedAt ?? ''))}
						<li class="text-danger-fg">
							The last attempt failed {when(b.lastFailure.finishedAt)}: {b.lastFailure.error}
						</li>
					{/if}
					<li>
						{#if b.activeTest}
							<Badge tone="info">
								{b.activeTest.status === 'running' ? 'Testing' : 'Test Queued'}
							</Badge>
							since {when(b.activeTest.startedAt ?? b.activeTest.queuedAt)}
						{:else if b.lastTest?.status === 'succeeded'}
							Last test restore {when(b.lastTest.finishedAt)}: worked,
							<span class="font-mono text-xs">{b.lastTest.fileName}</span>
							from {b.lastTest.destination} ({b.lastTest.tables} tables, {b.lastTest.rows?.toLocaleString()}
							rows, {b.lastTest.files} files{b.lastTest.earlier
								? `, ${b.lastTest.earlier} earlier backups`
								: ''}).
						{:else if b.lastTest}
							<span class="text-danger-fg">
								The last test restore failed {when(b.lastTest.finishedAt)}: {b.lastTest.error}
							</span>
						{:else}
							No test restore yet.
						{/if}
						{#if b.settings.testRestores && b.testNextRunAt}
							Next {when(b.testNextRunAt)}.
						{/if}
					</li>
				</ul>
				<div class="flex gap-2">
					<form method="POST" action="?/run" use:enhance={said}>
						<Button type="submit" disabled={!!b.active}>Back Up Now</Button>
					</form>
					{#if b.settings.testRestores}
						<form method="POST" action="?/test" use:enhance={said}>
							<Button type="submit" disabled={!!b.activeTest}>Test Restore Now</Button>
						</form>
					{/if}
				</div>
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
								{#if run.kind}
									<span class="text-xs text-fg-muted">
										· {run.kind === 'incremental' ? 'Changed Files' : 'All Files'}
									</span>
								{/if}
								{#if run.status === 'succeeded'}
									<span class="text-xs text-fg-muted">
										{size(run.sizeBytes)} · {run.tables} tables · {run.rows?.toLocaleString()} rows ·
										{run.files} files{run.filesUnchanged
											? ` (${run.filesUnchanged} unchanged)`
											: ''}{run.pruned ? ` · ${run.pruned} old deleted` : ''}
									</span>
								{:else if run.error}
									<span class="text-xs text-danger-fg">{run.error}</span>
								{/if}
								{#if run.uploads.length > 1 || run.uploads.some((u) => u.status === 'failed')}
									<span class="block text-xs text-fg-muted">
										{#each run.uploads as u (u.destinationId)}
											<span class="mr-2">
												{u.destination}: {u.status === 'succeeded' ? 'uploaded' : 'failed'}
											</span>
										{/each}
									</span>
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
