<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);
	let orgId = $state('');
	$effect(() => {
		if (adding && !orgId) orgId = data.orgs[0]?.value ?? '';
	});
	let programs = $derived(data.programs.filter((p) => p.orgId === orgId));
</script>

<PageTitle title="Questionnaires" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Questionnaires
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Cyber-insurance applications and security questionnaires, answered from the compliance
				program.
			</p>
		</div>
		{#if data.canAssess}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Start a Questionnaire
				</Button>
			</div>
		{/if}
	</div>

	{#if data.questionnaires.length === 0}
		<EmptyState
			title="No questionnaires yet"
			description="Start one from its questions, or a CSV of them."
		/>
	{:else}
		<Card>
			<ul class="divide-y divide-border" aria-label="Questionnaires">
				{#each data.questionnaires as q (q.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/compliance/questionnaires/[id]', { id: q.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{q.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{q.orgName}{#if q.requester}
									· for {q.requester}{/if}{#if q.dueOn}
									· due {q.dueOn}{/if}
							</p>
						</div>
						<span class="text-sm text-fg-muted">{q.answered} of {q.questions} answered</span>
						<Badge tone={q.status === 'submitted' ? 'success' : 'info'}>
							{q.status === 'submitted' ? 'Submitted' : 'Draft'}
						</Badge>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={adding} title="Start a questionnaire">
	<form
		id="questionnaire-form"
		method="POST"
		action="?/create"
		enctype="multipart/form-data"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		<Field label="For" for="q-org">
			<Select id="q-org" name="orgId" bind:value={orgId} options={data.orgs} />
		</Field>
		<Field label="Answer from program" for="q-program">
			<Select
				id="q-program"
				name="programId"
				options={[
					{ value: '', label: 'None' },
					...programs.map((p) => ({ value: p.value, label: p.label }))
				]}
			/>
		</Field>
		<Field label="Name" for="q-name" class="sm:col-span-2">
			<Input
				id="q-name"
				name="name"
				required
				maxlength={200}
				placeholder="Cyber insurance renewal 2027"
			/>
		</Field>
		<Field label="Who's asking" for="q-requester">
			<Input id="q-requester" name="requester" maxlength={200} />
		</Field>
		<Field label="Due" for="q-due">
			<Input id="q-due" name="dueOn" type="date" />
		</Field>
		<Field label="Questions, one per line" for="q-questions" class="sm:col-span-2">
			<textarea
				id="q-questions"
				name="questions"
				rows="5"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>
		<Field
			label="Or a CSV"
			for="q-file"
			class="sm:col-span-2"
			hint="With a question column, and optionally section."
		>
			<input id="q-file" name="file" type="file" accept=".csv,text/csv" class="text-sm text-fg" />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="questionnaire-form" variant="primary">Start It</Button>
	{/snippet}
</Dialog>
