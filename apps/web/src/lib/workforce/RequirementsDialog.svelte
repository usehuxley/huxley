<!--
	What a queue, ticket type or ticket requires: skills at a minimum level
	(weighed when assigning) and certifications (only holders get the work).
	Posts to `action` (see saveRequirements in requirements.server.ts).
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Select, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type Requirement = components['schemas']['Requirement'];
	let {
		open = $bindable(false),
		title,
		targetId,
		current,
		skills,
		certifications,
		action = '?/requirements'
	}: {
		open?: boolean;
		title: string;
		targetId: string;
		current: Requirement[];
		skills: { id: string; name: string }[];
		certifications: { id: string; vendor: string; name: string }[];
		action?: string;
	} = $props();

	let skillRows = $derived([
		...current.filter((r) => r.skillId),
		{ skillId: '', minLevel: 2 },
		{ skillId: '', minLevel: 2 }
	]);
</script>

<Dialog bind:open {title}>
	<form
		method="POST"
		{action}
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				await update({ reset: false });
				if (result.type === 'success') {
					toast.push({ title: 'Requirements saved.', tone: 'success' });
					open = false;
				} else if (result.type === 'failure') {
					const failed = result.data as { message?: string } | undefined;
					toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
				}
			}}
	>
		<input type="hidden" name="id" value={targetId} />
		<fieldset class="flex flex-col gap-2">
			<legend class="text-sm font-medium text-fg">Skills, at least at a level</legend>
			<p class="text-sm text-fg-muted">Weighed when assigning: partly met counts in part.</p>
			{#each skillRows as row, i (i)}
				<div class="grid grid-cols-[1fr_10rem] gap-2">
					<Select
						name="skillId"
						aria-label="Skill {i + 1}"
						value={row.skillId ?? ''}
						options={[
							{ value: '', label: 'No skill' },
							...skills.map((k) => ({ value: k.id, label: k.name }))
						]}
					/>
					<Select
						name="minLevel"
						aria-label="Skill {i + 1} level"
						value={String(row.minLevel ?? 2)}
						options={[
							{ value: '1', label: '1 · Learning' },
							{ value: '2', label: '2 · Working' },
							{ value: '3', label: '3 · Proficient' },
							{ value: '4', label: '4 · Expert' }
						]}
					/>
				</div>
			{/each}
		</fieldset>
		{#if certifications.length > 0}
			<fieldset class="flex flex-col gap-1.5">
				<legend class="text-sm font-medium text-fg">Certifications</legend>
				<p class="text-sm text-fg-muted">Required: only people holding them get this work.</p>
				{#each certifications as c (c.id)}
					<label class="flex items-center gap-2 text-sm text-fg">
						<input
							type="checkbox"
							name="certificationId"
							value={c.id}
							checked={current.some((r) => r.certificationId === c.id)}
						/>
						{c.vendor}
						{c.name}
					</label>
				{/each}
			</fieldset>
		{/if}
		<div class="flex justify-end gap-2">
			<Button onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>
