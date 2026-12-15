<script lang="ts">
	import { Field, Input, Select } from '@usehuxley/ui';
	import { STORY_TYPES, LABEL_TONES } from './labels.ts';

	type Ref = { id: string; name: string };
	type Props = {
		refs: {
			states: Ref[];
			labels: (Ref & { color: string })[];
			epics: (Ref & { orgId: string })[];
			iterations: Ref[];
			people: Ref[];
			orgs: (Ref & { kind: string })[];
		};
		/** The story being changed; none to create one. */
		story?: {
			orgId: string;
			forClient: boolean;
			storyType: string;
			title: string;
			description: string;
			stateId: string;
			epicId?: string | null;
			iterationId?: string | null;
			ownerIds: string[];
			labelIds: string[];
			requesterUserId?: string | null;
			estimate?: number | null;
			deadline?: string | null;
			billable: boolean;
		};
		errors?: Record<string, string>;
		/** Preselected organization for a new story. */
		orgId?: string;
	};

	let { refs, story, errors = {}, orgId: preselected }: Props = $props();

	// The organization (new stories only) decides the epics and billing.
	// svelte-ignore state_referenced_locally
	let org = $state(story?.orgId ?? preselected ?? refs.orgs[0]?.id ?? '');
	let forClient = $derived(
		story ? story.forClient : refs.orgs.find((o) => o.id === org)?.kind === 'client'
	);
	let epics = $derived(refs.epics.filter((e) => e.orgId === (story?.orgId ?? org)));
	const none = { value: '', label: 'None' };
</script>

<div class="flex flex-col gap-4">
	{#if !story}
		<Field label="For" for="story-org" hint="Your own organization for internal work, or a client.">
			<Select
				id="story-org"
				name="orgId"
				bind:value={org}
				options={refs.orgs.map((o) => ({
					value: o.id,
					label: o.kind === 'client' ? o.name : `${o.name} (internal)`
				}))}
			/>
		</Field>
	{/if}
	<div class="grid gap-4 sm:grid-cols-[10rem_1fr]">
		<Field label="Type" for="story-type">
			<Select
				id="story-type"
				name="storyType"
				value={story?.storyType ?? 'feature'}
				options={STORY_TYPES.map((t) => ({ value: t.value, label: t.label }))}
			/>
		</Field>
		<Field label="Title" for="story-title" required error={errors.title}>
			<Input id="story-title" name="title" required maxlength={300} value={story?.title ?? ''} />
		</Field>
	</div>
	<Field
		label="Description"
		for="story-description"
		hint="Markdown: **bold**, lists, `code`, links."
		error={errors.description}
	>
		<textarea
			id="story-description"
			name="description"
			rows="8"
			maxlength={100000}
			class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg"
			>{story?.description ?? ''}</textarea
		>
	</Field>
	<div class="grid gap-4 sm:grid-cols-2">
		<Field label="State" for="story-state" error={errors.stateId}>
			<Select
				id="story-state"
				name="stateId"
				value={story?.stateId ?? refs.states[0]?.id ?? ''}
				options={refs.states.map((s) => ({ value: s.id, label: s.name }))}
			/>
		</Field>
		<Field label="Estimate" for="story-estimate" hint="Points." error={errors.estimate}>
			<Input
				id="story-estimate"
				name="estimate"
				type="number"
				min={0}
				max={1000}
				value={story?.estimate ?? ''}
			/>
		</Field>
		<Field label="Epic" for="story-epic" error={errors.epicId}>
			<Select
				id="story-epic"
				name="epicId"
				value={story?.epicId ?? ''}
				options={[none, ...epics.map((e) => ({ value: e.id, label: e.name }))]}
			/>
		</Field>
		<Field label="Iteration" for="story-iteration">
			<Select
				id="story-iteration"
				name="iterationId"
				value={story?.iterationId ?? ''}
				options={[none, ...refs.iterations.map((i) => ({ value: i.id, label: i.name }))]}
			/>
		</Field>
		<Field label="Requester" for="story-requester">
			<Select
				id="story-requester"
				name="requesterUserId"
				value={story?.requesterUserId ?? ''}
				options={[
					{ value: '', label: story ? 'Nobody' : 'You' },
					...refs.people.map((p) => ({ value: p.id, label: p.name }))
				]}
			/>
		</Field>
		<Field label="Deadline" for="story-deadline">
			<Input id="story-deadline" name="deadline" type="date" value={story?.deadline ?? ''} />
		</Field>
	</div>
	<fieldset class="flex flex-col gap-2">
		<legend class="mb-1 text-sm font-medium text-fg">Owners</legend>
		<div class="grid max-h-36 gap-1.5 overflow-y-auto sm:grid-cols-3">
			{#each refs.people as person (person.id)}
				<label class="flex items-center gap-2 text-sm text-fg">
					<input
						type="checkbox"
						name="ownerId"
						value={person.id}
						checked={story?.ownerIds.includes(person.id) ?? false}
					/>
					{person.name}
				</label>
			{/each}
		</div>
		{#if errors.ownerIds}<p class="text-sm text-danger">{errors.ownerIds}</p>{/if}
	</fieldset>
	{#if refs.labels.length}
		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Labels</legend>
			<div class="flex flex-wrap gap-1.5">
				{#each refs.labels as label (label.id)}
					<label
						class="flex cursor-pointer items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-medium {LABEL_TONES[
							label.color
						] ?? LABEL_TONES.slate}"
					>
						<input
							type="checkbox"
							name="labelId"
							value={label.id}
							class="size-3"
							checked={story?.labelIds.includes(label.id) ?? false}
						/>
						{label.name}
					</label>
				{/each}
			</div>
		</fieldset>
	{/if}
	{#if forClient}
		<input type="hidden" name="billableShown" value="1" />
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="billable" checked={story?.billable ?? true} />
			Billable: time logged on it is billed to the client
		</label>
		{#if errors.billable}<p class="text-sm text-danger">{errors.billable}</p>{/if}
	{/if}
</div>
