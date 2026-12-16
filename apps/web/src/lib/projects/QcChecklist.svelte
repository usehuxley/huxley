<script lang="ts">
	import { enhance } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';

	type Project = components['schemas']['Project'];
	type Item = components['schemas']['ProjectQcItem'];
	let {
		project,
		canWrite,
		canManage
	}: { project: Project; canWrite: boolean; canManage: boolean } = $props();

	let groups = $derived(
		[
			{ id: null as string | null, name: 'Whole project' },
			...project.phases.map((ph) => ({ id: ph.id, name: ph.name }))
		]
			.map((g) => ({
				...g,
				items: project.qcItems.filter((q) => (q.phaseId ?? null) === g.id)
			}))
			.filter((g) => g.items.length > 0)
	);
	let progress = $derived(project.qcProgress);
	let percent = $derived(
		progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0
	);
	const phaseOptions = $derived([
		{ value: '', label: 'Whole project' },
		...project.phases.map((ph) => ({ value: ph.id, label: ph.name }))
	]);
	const when = (q: Item) => (q.checkedAt ? new Date(q.checkedAt).toLocaleString() : '');
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });
</script>

<Card
	title="QC Checklist"
	description="What has to be confirmed before the work is done. Each check-off records who confirmed it and when."
>
	<div class="flex flex-col gap-4">
		{#if progress.total > 0}
			<div>
				<p class="text-sm text-fg" aria-label="QC progress">
					{progress.done} of {progress.total} checked
					{#if project.qcRequired && progress.done < progress.total}
						<span class="text-fg-muted">· the project can't be completed until all are</span>
					{/if}
				</p>
				<div class="mt-1 h-2 rounded bg-surface-sunken" aria-hidden="true">
					<div
						class="h-2 rounded {percent === 100 ? 'bg-success' : 'bg-accent'}"
						style="width: {percent}%"
					></div>
				</div>
			</div>
		{/if}
		{#each groups as g (g.id ?? 'project')}
			<section>
				<h3 class="mb-1 text-sm font-semibold text-fg">{g.name}</h3>
				<ul class="flex flex-col divide-y divide-border" aria-label="{g.name} QC items">
					{#each g.items as q (q.id)}
						<li class="flex flex-col gap-1 py-2 text-sm" aria-label={q.title}>
							<div class="flex flex-wrap items-center justify-between gap-2">
								<span class="flex items-center gap-2 text-fg">
									<span aria-hidden="true" class={q.checkedAt ? 'text-success' : 'text-fg-subtle'}>
										{q.checkedAt ? '☑' : '☐'}
									</span>
									{q.title}
								</span>
								<span class="flex flex-wrap items-center gap-2">
									{#if q.checkedAt}
										<Badge tone="success">Checked</Badge>
										<span class="text-xs text-fg-muted">
											by {q.checkedByName ?? 'someone'} · {when(q)}
										</span>
										{#if canWrite}
											<form method="POST" action="?/qcCheck" use:enhance>
												<input type="hidden" name="item" value={q.id} />
												<input type="hidden" name="checked" value="false" />
												<Button
													type="submit"
													size="sm"
													variant="ghost"
													aria-label="Undo check of {q.title}"
												>
													Undo
												</Button>
											</form>
										{/if}
									{/if}
									{#if canManage}
										<form
											method="POST"
											action="?/qcDelete"
											use:enhance={({ cancel }) => {
												if (!confirm(`Remove the QC item “${q.title}”?`)) cancel();
											}}
										>
											<input type="hidden" name="item" value={q.id} />
											<Button
												type="submit"
												size="sm"
												variant="ghost"
												aria-label="Remove QC item {q.title}"
											>
												Remove
											</Button>
										</form>
									{/if}
								</span>
							</div>
							{#if q.checkedAt && q.note}
								<p class="pl-6 text-xs text-fg-muted">Note: {q.note}</p>
							{/if}
							{#if !q.checkedAt && canWrite}
								<form
									method="POST"
									action="?/qcCheck"
									class="flex flex-wrap items-center gap-2 pl-6"
									use:enhance
								>
									<input type="hidden" name="item" value={q.id} />
									<input type="hidden" name="checked" value="true" />
									<Input
										name="note"
										maxlength={2000}
										placeholder="Note (optional)"
										aria-label="Note for {q.title}"
										class="max-w-sm"
									/>
									<Button type="submit" size="sm" aria-label="Check off {q.title}">
										Check Off
									</Button>
								</form>
							{/if}
							{#if canManage}
								<details class="pl-6">
									<summary class="cursor-pointer text-xs text-fg-muted">Edit</summary>
									<form
										method="POST"
										action="?/qcEdit"
										class="mt-2 flex flex-wrap items-end gap-2"
										use:enhance={keep}
									>
										<input type="hidden" name="item" value={q.id} />
										<Field label="Item" for="qc-title-{q.id}" class="min-w-48 flex-1">
											<Input
												id="qc-title-{q.id}"
												name="title"
												value={q.title}
												required
												maxlength={300}
											/>
										</Field>
										<Field label="Phase" for="qc-phase-{q.id}" class="w-48">
											<Select
												id="qc-phase-{q.id}"
												name="phaseId"
												value={q.phaseId ?? ''}
												options={phaseOptions}
											/>
										</Field>
										<Button type="submit" size="sm">Save Item</Button>
									</form>
								</details>
							{/if}
						</li>
					{/each}
				</ul>
			</section>
		{:else}
			<p class="text-sm text-fg-muted">No QC items yet.</p>
		{/each}
		{#if canManage}
			<form
				method="POST"
				action="?/qcAdd"
				class="flex flex-wrap items-end gap-2 border-t border-border pt-3"
				use:enhance
			>
				<Field label="New QC item" for="qc-new-title" class="min-w-48 flex-1">
					<Input id="qc-new-title" name="title" required maxlength={300} />
				</Field>
				<Field label="For" for="qc-new-phase" class="w-48">
					<Select id="qc-new-phase" name="phaseId" options={phaseOptions} />
				</Field>
				<Button type="submit">Add QC Item</Button>
			</form>
			<form
				method="POST"
				action="?/qcRequired"
				class="flex flex-wrap items-center gap-2"
				use:enhance={keep}
			>
				<input type="hidden" name="version" value={project.version} />
				<label class="flex items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="qcRequired" checked={project.qcRequired} />
					Require every QC item checked before the project is completed
				</label>
				<Button type="submit" size="sm" variant="ghost">Save</Button>
			</form>
		{/if}
	</div>
</Card>
