<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, Input, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	type Role = (typeof data.roles)[number];
	let open = $state(false);
	let editing: Role | null = $state(null);
	let errors: Record<string, string> = $derived(form?.errors ?? {});

	const done =
		(message: string, after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Account Team Roles · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Account Team Roles"
		description="The roles your people hold on a client's account team, such as Account Manager or Primary Technician. They're set on each client's Overview."
	>
		{#snippet actions()}
			<Button
				onclick={() => {
					editing = null;
					open = true;
				}}
			>
				<Plus size={16} /> New Role
			</Button>
		{/snippet}
		<ul class="flex flex-col divide-y divide-border" aria-label="Account team roles">
			{#each data.roles as r (r.id)}
				<li class="flex items-center justify-between gap-3 py-2 first:pt-0">
					<span class="text-sm text-fg">{r.name}</span>
					<div class="flex shrink-0 gap-2">
						<Button
							size="sm"
							onclick={() => {
								editing = r;
								open = true;
							}}
						>
							Rename
						</Button>
						<form method="POST" action="?/archive" use:enhance={done('Role archived.')}>
							<input type="hidden" name="id" value={r.id} />
							<Button size="sm" type="submit" variant="ghost" aria-label="Archive {r.name}">
								Archive
							</Button>
						</form>
					</div>
				</li>
			{/each}
		</ul>
	</Card>
</div>

<Dialog bind:open title={editing ? `Rename ${editing.name}` : 'New role'}>
	<form
		method="POST"
		action="?/save"
		class="flex flex-col gap-4"
		use:enhance={done('Role saved.', () => (open = false))}
	>
		{#if editing}
			<input type="hidden" name="id" value={editing.id} />
			<input type="hidden" name="version" value={editing.version} />
		{/if}
		<Field label="Name" for="team-role-name" error={errors.name}>
			<Input id="team-role-name" name="name" required maxlength={60} value={editing?.name ?? ''} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>
