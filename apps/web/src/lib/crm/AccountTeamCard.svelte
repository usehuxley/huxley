<!-- A client's account team: who looks after it, by role. One person may
     hold several roles, and a role may have several people. -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { X } from '@lucide/svelte';
	import { Button, Card, Field, Select, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type Option = { value: string; label: string };
	let {
		members,
		roles,
		people,
		canManage
	}: {
		members: components['schemas']['AccountTeamMember'][];
		roles: Option[];
		people: Option[];
		canManage: boolean;
	} = $props();

	// The roles in the list's order, each with its people.
	let byRole = $derived.by(() => {
		const groups: { roleId: string; roleName: string; members: typeof members }[] = [];
		for (const m of members) {
			const group = groups.find((g) => g.roleId === m.roleId);
			if (group) group.members.push(m);
			else groups.push({ roleId: m.roleId, roleName: m.roleName, members: [m] });
		}
		return groups;
	});

	let userId = $state('');
	let roleId = $state('');

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				const data = result.data as { team?: { done?: string } } | undefined;
				toast.push({ title: data?.team?.done ?? 'Saved.', tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const data = result.data as { team?: { message?: string } } | undefined;
				toast.push({ title: data?.team?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<Card
	title="Account Team"
	description="Who looks after this client, and as what. Roles are kept under Settings → Account Team Roles."
>
	{#if byRole.length === 0}
		<p class="text-sm text-fg-muted">No one is on this client's account team yet.</p>
	{:else}
		<dl
			class="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[max-content_1fr]"
			aria-label="Account team"
		>
			{#each byRole as group (group.roleId)}
				<dt class="font-medium text-fg-muted">{group.roleName}</dt>
				<dd class="flex flex-wrap gap-2">
					{#each group.members as m (m.id)}
						<span
							class="inline-flex items-center gap-1 rounded-full border border-border px-2.5 py-0.5"
						>
							<span class="text-fg" title={m.userEmail}>{m.userName}</span>
							{#if canManage}
								<form method="POST" action="?/teamRemove" class="contents" use:enhance={done()}>
									<input type="hidden" name="memberId" value={m.id} />
									<button
										type="submit"
										class="text-fg-muted hover:text-danger"
										aria-label="Take {m.userName} off as {m.roleName}"
									>
										<X size={14} />
									</button>
								</form>
							{/if}
						</span>
					{/each}
				</dd>
			{/each}
		</dl>
	{/if}
	{#if canManage && people.length > 0 && roles.length > 0}
		<form
			method="POST"
			action="?/teamAdd"
			class="mt-4 flex flex-wrap items-end gap-3 border-t border-border pt-4"
			use:enhance={done(() => (userId = ''))}
		>
			<Field label="Person" for="team-user">
				<Select
					id="team-user"
					name="userId"
					bind:value={userId}
					options={people}
					placeholder="Choose someone"
					required
				/>
			</Field>
			<Field label="Role" for="team-role">
				<Select
					id="team-role"
					name="roleId"
					bind:value={roleId}
					options={roles}
					placeholder="Choose a role"
					required
				/>
			</Field>
			<Button type="submit">Add to Team</Button>
		</form>
	{/if}
</Card>
