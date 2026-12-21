<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { IMPL_STATUSES, RESPONSIBILITIES, implTone, label } from '#lib/compliance/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let c = $derived(data.control);
	let kind = $state('note');
	let replacing = $state('');
	let current = $derived(data.evidence.filter((e) => e.current));

	const KINDS: Record<string, string> = {
		file: 'File',
		link: 'Link',
		note: 'Note',
		test: 'Test result'
	};
	const when = (s: string) => new Date(s).toLocaleDateString();
	// Built-in test workflows (Microsoft 365, Entra ID, Intune) to start from.
	const TEMPLATES = [
		['m365-mfa-registered', 'MFA registered for every user'],
		['m365-admins-mfa', 'Every admin has MFA'],
		['entra-mfa-enforced', 'MFA is enforced'],
		['intune-devices-compliant', 'Devices are compliant'],
		['intune-devices-encrypted', 'Devices are encrypted']
	] as const;
</script>

<PageTitle title={`${c.ref} · ${data.program.name}`} />

<div class="flex flex-col gap-5">
	<div>
		<a
			href="{resolve('/(app)/compliance/programs/[id]', { id: data.program.id })}?tab=controls"
			class="text-sm text-fg-muted hover:text-fg"
		>
			{data.program.name}
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			<span class="font-mono">{c.ref}</span>
			{c.name}
		</h1>
		<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
			<Badge tone={implTone(c.status)}>{label(IMPL_STATUSES, c.status)}</Badge>
			<span>
				{label(RESPONSIBILITIES, c.responsibility)}{c.thirdParty ? `: ${c.thirdParty}` : ''}
			</span>
			<span>· {c.requirementCount} requirements</span>
			{#if c.notes}<span>· {c.notes}</span>{/if}
		</p>
	</div>

	<Card
		title="Evidence"
		description="{current.length} current. Evidence isn't changed once kept: add newer evidence to replace it."
	>
		{#if data.evidence.length === 0}
			<p class="text-sm text-fg-muted">No evidence yet.</p>
		{:else}
			<ul class="divide-y divide-border" aria-label="Evidence">
				{#each data.evidence as e (e.id)}
					<li class="flex flex-wrap items-start gap-3 py-2.5" class:opacity-60={!e.current}>
						<div class="min-w-0 flex-1">
							<p class="text-sm font-medium text-fg">
								{#if e.kind === 'file'}
									<!-- eslint-disable svelte/no-navigation-without-resolve -->
									<a href="/compliance/evidence/{e.id}/file" class="hover:underline">{e.title}</a>
									<!-- eslint-enable svelte/no-navigation-without-resolve -->
								{:else if e.kind === 'link' && e.url}
									<!-- eslint-disable svelte/no-navigation-without-resolve -->
									<a href={e.url} class="hover:underline" rel="noreferrer noopener" target="_blank">
										{e.title}
									</a>
									<!-- eslint-enable svelte/no-navigation-without-resolve -->
								{:else}
									{e.title}
								{/if}
							</p>
							{#if e.body}<p class="text-sm whitespace-pre-line text-fg-muted">{e.body}</p>{/if}
							<p class="text-xs text-fg-subtle">
								{KINDS[e.kind]} · {when(e.collectedAt)}{#if e.collectedByName}
									· {e.collectedByName}{/if}{#if e.validUntil}
									· valid until {e.validUntil}{/if}
							</p>
						</div>
						<div class="flex items-center gap-2">
							{#if e.kind === 'test'}
								<Badge tone={e.passed ? 'success' : 'danger'}>
									{e.passed ? 'Passed' : 'Failed'}
								</Badge>
							{/if}
							{#if e.supersededBy}
								<Badge>Replaced</Badge>
							{:else if !e.current}
								<Badge tone="warning">Expired</Badge>
							{:else if data.canAssess && e.kind !== 'test'}
								<Button
									size="sm"
									variant="ghost"
									onclick={() => (replacing = e.id)}
									aria-label="Replace {e.title}"
								>
									Replace
								</Button>
							{/if}
						</div>
					</li>
				{/each}
			</ul>
		{/if}

		{#if data.canAssess}
			<div class="mt-4 border-t border-border pt-4">
				<h3 class="mb-2 text-sm font-semibold text-fg">
					{replacing
						? `Replace ${data.evidence.find((e) => e.id === replacing)?.title ?? ''}`
						: 'Add evidence'}
				</h3>
				<div class="mb-3 flex gap-2" role="group" aria-label="Kind of evidence">
					{#each [['note', 'Note'], ['link', 'Link'], ['file', 'File']] as [k, l] (k)}
						<Button
							size="sm"
							variant={kind === k ? 'primary' : 'secondary'}
							onclick={() => (kind = k)}
						>
							{l}
						</Button>
					{/each}
					{#if replacing}
						<Button size="sm" variant="ghost" onclick={() => (replacing = '')}>
							Cancel Replacing
						</Button>
					{/if}
				</div>
				<form
					method="POST"
					action={kind === 'file' ? '?/upload' : '?/addEvidence'}
					enctype={kind === 'file' ? 'multipart/form-data' : undefined}
					class="grid gap-3 sm:grid-cols-2"
					use:enhance={toasted(() => (replacing = ''))}
				>
					<input type="hidden" name="kind" value={kind} />
					<input type="hidden" name="supersedes" value={replacing} />
					<Field label="Title" for="evidence-title" class="sm:col-span-2">
						<Input id="evidence-title" name="title" required={kind !== 'file'} maxlength={300} />
					</Field>
					{#if kind === 'note'}
						<Field label="Note" for="evidence-body" class="sm:col-span-2">
							<textarea
								id="evidence-body"
								name="body"
								required
								rows="3"
								maxlength={20000}
								class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
							></textarea>
						</Field>
					{:else if kind === 'link'}
						<Field label="Link" for="evidence-url" class="sm:col-span-2">
							<Input id="evidence-url" name="url" type="url" required placeholder="https://" />
						</Field>
					{:else}
						<Field label="File" for="evidence-file" class="sm:col-span-2">
							<input id="evidence-file" name="file" type="file" required class="text-sm text-fg" />
						</Field>
					{/if}
					<Field
						label="Valid until"
						for="evidence-valid"
						hint="Optional: when it needs collecting again."
					>
						<Input id="evidence-valid" name="validUntil" type="date" />
					</Field>
					<div class="flex items-end sm:col-span-2">
						<Button type="submit" variant="primary">Keep It</Button>
					</div>
				</form>
			</div>
		{/if}
	</Card>

	<Card
		title="Automated Tests"
		description="A test is a workflow that checks this control on its own schedule and records what it found with the “Record a control test” step, passing the test's ID."
	>
		{#if data.tests.length === 0}
			<EmptyState title="No tests" description="Add one to collect evidence automatically." />
		{:else}
			<ul class="divide-y divide-border" aria-label="Control tests">
				{#each data.tests as t (t.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<p class="text-sm font-medium text-fg">{t.name}</p>
							<p class="text-xs text-fg-subtle">
								ID <code class="font-mono">{t.id}</code> · valid {t.validityDays} days
								{#if t.workflowName}· runs {t.workflowName}{/if}
								{#if t.lastRunAt}· last {when(t.lastRunAt)}{/if}
							</p>
							{#if !t.workflowId}
								<p class="mt-1 flex flex-wrap gap-x-3 text-xs">
									<span class="text-fg-subtle">Start its workflow from a template:</span>
									{#each TEMPLATES as [key, name] (key)}
										<a
											href="{resolve('/(app)/workflows/templates/[key]', {
												key
											})}?binding.test_id={t.id}"
											class="text-accent hover:underline"
										>
											{name}
										</a>
									{/each}
								</p>
							{/if}
						</div>
						{#if t.lastResult}
							<Badge tone={t.lastResult === 'pass' ? 'success' : 'danger'}>
								{t.lastResult === 'pass' ? 'Passing' : 'Failing'}
							</Badge>
						{/if}
						{#if !t.active}<Badge>Paused</Badge>{/if}
						{#if data.canAssess}
							<form method="POST" action="?/toggleTest" use:enhance={toasted()}>
								<input type="hidden" name="testId" value={t.id} />
								<input type="hidden" name="name" value={t.name} />
								<input type="hidden" name="workflowId" value={t.workflowId ?? ''} />
								<input type="hidden" name="validityDays" value={t.validityDays} />
								<input type="hidden" name="active" value={t.active ? 'false' : 'true'} />
								<Button size="sm" variant="ghost" type="submit">
									{t.active ? 'Pause' : 'Resume'}
								</Button>
							</form>
							<form method="POST" action="?/deleteTest" use:enhance={toasted()}>
								<input type="hidden" name="testId" value={t.id} />
								<Button size="sm" variant="ghost" type="submit" aria-label="Remove {t.name}">
									Remove
								</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if data.canAssess}
			<form
				method="POST"
				action="?/addTest"
				class="mt-4 grid gap-3 border-t border-border pt-4 sm:grid-cols-3"
				use:enhance={toasted()}
			>
				<Field label="Test name" for="test-name" class="sm:col-span-2">
					<Input
						id="test-name"
						name="name"
						required
						maxlength={200}
						placeholder="MFA registered for every user"
					/>
				</Field>
				<Field label="Valid for (days)" for="test-days">
					<Input id="test-days" name="validityDays" type="number" min="1" max="730" value="30" />
				</Field>
				{#if data.workflows.length > 0}
					<Field label="Workflow" for="test-workflow" class="sm:col-span-3">
						<Select
							id="test-workflow"
							name="workflowId"
							options={[{ value: '', label: 'Choose later' }, ...data.workflows]}
						/>
					</Field>
				{/if}
				<div class="sm:col-span-3"><Button type="submit">Add the Test</Button></div>
			</form>
		{/if}
	</Card>
</div>
