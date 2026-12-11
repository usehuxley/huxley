<!--
	The Organization and Project fields of a list page's New … dialog. The
	project starts as the one in the address (`?project=`, e.g. from a
	project page's New Workflow, or while the list shows that project), and
	picking it picks its organization: a project only holds its own
	organization's items. Posts `orgId` and `projectId` (empty: none).
-->
<script lang="ts">
	import { page } from '$app/state';
	import { Field, Select } from '@usehuxley/ui';
	import { untrack } from 'svelte';
	import { PROJECT_PARAM, type ProjectRef } from './projects.ts';

	let {
		orgs,
		projects = [],
		canManageProjects = false,
		orgId = $bindable('')
	}: {
		orgs: { id: string; name: string }[];
		projects?: ProjectRef[];
		/** May put new items in a project (`engine_project:manage`). */
		canManageProjects?: boolean;
		orgId?: string;
	} = $props();

	// As the dialog opens: the project the address names, and its organization.
	const initial = untrack(() =>
		canManageProjects
			? projects.find((p) => p.id === page.url.searchParams.get(PROJECT_PARAM))
			: undefined
	);
	let projectId = $state(initial?.id ?? '');
	if (initial?.orgId) orgId = initial.orgId;
	let orgOptions = $derived(orgs.map((o) => ({ value: o.id, label: o.name })));
	let choices = $derived(
		projects
			.filter((p) => !p.orgId || p.orgId === orgId)
			.toSorted((a, b) => a.name.localeCompare(b.name))
	);
	// Another organization: its projects, not this one's.
	$effect(() => {
		if (projectId && !choices.some((p) => p.id === projectId)) projectId = '';
	});
</script>

{#if orgs.length > 1}
	<Field label="Organization" for="orgId">
		<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
	</Field>
{:else}
	<input type="hidden" name="orgId" value={orgId} />
{/if}
{#if canManageProjects && choices.length}
	<Field label="Project" for="projectId" hint="An engine project to put it in. Optional.">
		<Select
			id="projectId"
			name="projectId"
			options={[
				{ value: '', label: 'No project' },
				...choices.map((p) => ({ value: p.id, label: p.name }))
			]}
			bind:value={projectId}
		/>
	</Field>
{/if}
