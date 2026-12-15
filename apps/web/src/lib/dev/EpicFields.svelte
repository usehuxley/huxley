<script lang="ts">
	import { Field, Input, Select } from '@usehuxley/ui';
	import { EPIC_STATES } from './labels.ts';

	type Props = {
		people: { id: string; name: string }[];
		/** Organizations to pick from (new epics only). */
		orgs?: { id: string; name: string; kind: string }[];
		epic?: {
			name: string;
			description: string;
			state: string;
			ownerUserId?: string | null;
			deadline?: string | null;
		};
	};
	let { people, orgs, epic }: Props = $props();
</script>

<div class="flex flex-col gap-4">
	{#if orgs}
		<Field label="For" for="epic-org" hint="Your own organization for internal work, or a client.">
			<Select
				id="epic-org"
				name="orgId"
				options={orgs.map((o) => ({
					value: o.id,
					label: o.kind === 'client' ? o.name : `${o.name} (internal)`
				}))}
			/>
		</Field>
	{/if}
	<Field label="Name" for="epic-name" required>
		<Input id="epic-name" name="name" required maxlength={200} value={epic?.name ?? ''} />
	</Field>
	<Field label="Description" for="epic-description" hint="Markdown.">
		<textarea
			id="epic-description"
			name="description"
			rows="5"
			class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg"
			>{epic?.description ?? ''}</textarea
		>
	</Field>
	<div class="grid gap-4 sm:grid-cols-3">
		<Field label="State" for="epic-state">
			<Select
				id="epic-state"
				name="state"
				value={epic?.state ?? 'todo'}
				options={EPIC_STATES.map((s) => ({ ...s }))}
			/>
		</Field>
		<Field label="Owner" for="epic-owner">
			<Select
				id="epic-owner"
				name="ownerUserId"
				value={epic?.ownerUserId ?? ''}
				options={[
					{ value: '', label: 'Nobody' },
					...people.map((p) => ({ value: p.id, label: p.name }))
				]}
			/>
		</Field>
		<Field label="Deadline" for="epic-deadline">
			<Input id="epic-deadline" name="deadline" type="date" value={epic?.deadline ?? ''} />
		</Field>
	</div>
</div>
