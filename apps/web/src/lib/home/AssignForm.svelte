<!--
	Assigns a Home dashboard (sc-263): for everyone at an organization (its
	default), a role, a team or a person, at an organization and those below
	it. Either the organization or the dashboard is given (Settings → Home
	Dashboards picks the dashboard; a dashboard's page picks the organization).
-->
<script lang="ts">
	import type { SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import PersonSearchField from '#lib/people/PersonSearchField.svelte';

	type Option = { value: string; label: string };
	let {
		orgId = null,
		orgs = [],
		dashboardId = null,
		dashboards = [],
		teams,
		roles,
		problem = null,
		action = '?/setHome',
		onsubmit,
		oncancel
	}: {
		/** The organization it's set at, or pick one from `orgs`. */
		orgId?: string | null;
		orgs?: Option[];
		/** The dashboard, or pick one from `dashboards`. */
		dashboardId?: string | null;
		dashboards?: Option[];
		teams: Option[];
		roles: Option[];
		problem?: string | null;
		action?: string;
		onsubmit?: SubmitFunction;
		oncancel?: () => void;
	} = $props();

	let target = $state('org');
	let pickedOrg = $state('');
	let pickedDashboard = $state('');
	let targetId = $state('');
	$effect(() => {
		if (!pickedOrg) pickedOrg = orgs[0]?.value ?? '';
		if (!pickedDashboard) pickedDashboard = dashboards[0]?.value ?? '';
	});
	let choices = $derived(target === 'role' ? roles : teams);
	let personId = $state('');
	$effect(() => {
		if ((target === 'role' || target === 'team') && !choices.some((c) => c.value === targetId)) {
			targetId = choices[0]?.value ?? '';
		}
	});
	const FOR = [
		{ value: 'org', label: 'Everyone (the organization’s default)' },
		{ value: 'role', label: 'A role' },
		{ value: 'team', label: 'A team' },
		{ value: 'user', label: 'A person' }
	];
</script>

<form method="POST" {action} use:enhance={onsubmit} class="flex flex-col gap-4">
	{#if orgId}
		<input type="hidden" name="orgId" value={orgId} />
	{:else}
		<Field label="Organization" for="home-org" hint="For it and the organizations below it.">
			<Select id="home-org" name="orgId" bind:value={pickedOrg} options={orgs} />
		</Field>
	{/if}
	{#if dashboardId}
		<input type="hidden" name="dashboardId" value={dashboardId} />
	{:else}
		<Field label="Dashboard" for="home-dashboard">
			<Select
				id="home-dashboard"
				name="dashboardId"
				bind:value={pickedDashboard}
				options={dashboards}
			/>
		</Field>
	{/if}
	<Field label="For" for="home-target">
		<Select id="home-target" name="target" bind:value={target} options={FOR} />
	</Field>
	{#if target === 'user'}
		<Field label="Person" for="home-target-person" hint="Search by name or email.">
			<PersonSearchField id="home-target-person" name="targetId" bind:value={personId} inline />
		</Field>
	{:else if target !== 'org'}
		<Field label={target === 'role' ? 'Role' : 'Team'} for="home-target-id">
			<Select id="home-target-id" name="targetId" bind:value={targetId} options={choices} />
		</Field>
	{/if}
	{#if target === 'role' || target === 'team'}
		<Field
			label="Priority"
			for="home-priority"
			hint="For someone in several {target === 'role'
				? 'roles'
				: 'teams'} with a Home dashboard: the lowest number wins (0 to 1000)."
		>
			<Input id="home-priority" name="priority" type="number" min={0} max={1000} value="0" />
		</Field>
	{/if}
	{#if problem}
		<p class="text-sm text-danger" role="alert">{problem}</p>
	{/if}
	<div class="flex justify-end gap-2">
		{#if oncancel}<Button variant="ghost" onclick={oncancel}>Cancel</Button>{/if}
		<Button type="submit" variant="primary">Set as Home</Button>
	</div>
</form>
