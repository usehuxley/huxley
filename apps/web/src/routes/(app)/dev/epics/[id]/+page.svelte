<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArticleBody, Button, Card, Dialog, toast, Table, Th, TableView } from '@usehuxley/ui';
	import { Pencil, Plus, Trash2 } from '@lucide/svelte';
	import EpicFields from '#lib/dev/EpicFields.svelte';
	import Progress from '#lib/dev/Progress.svelte';
	import StoryRow from '#lib/dev/StoryRow.svelte';
	import { epicStateLabel } from '#lib/dev/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let epic = $derived(data.epic);
	let editing = $state(false);
	let confirmDelete = $state(false);
	const person = (id?: string | null) =>
		(id && data.refs.people.find((p) => p.id === id)?.name) || null;
	const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });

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

	const storyView = new TableView(() => data.stories, {
		story: (story) => story.title,
		state: (story) => story.stateName,
		owners: (story) => data.refs.people.find((p) => p.id === story.ownerIds[0])?.name,
		for: (story) => (story.forClient ? story.orgName : 'Internal'),
		points: (story) => story.estimate
	});
</script>

<PageTitle title={`${epic.name} · Epics`} />

<div class="flex flex-col gap-5">
	<header class="flex flex-col gap-2">
		<a href={resolve('/(app)/dev/epics')} class="text-sm text-fg-muted hover:text-fg">← Epics</a>
		<div class="flex flex-wrap items-center justify-between gap-3">
			<h1 class="text-2xl font-semibold text-fg">{epic.name}</h1>
			{#if data.canWrite}
				<div class="flex gap-2">
					<Button href="/dev/stories/new?org={epic.orgId}"><Plus size={15} /> New Story</Button>
					<Button onclick={() => (editing = true)}><Pencil size={15} /> Edit</Button>
					<Button variant="ghost" onclick={() => (confirmDelete = true)}>
						<Trash2 size={15} /> Delete
					</Button>
				</div>
			{/if}
		</div>
		<p class="text-sm text-fg-muted">
			{epicStateLabel(epic.state)} · {epic.orgName}{#if person(epic.ownerUserId)}
				· {person(epic.ownerUserId)}{/if}{#if epic.deadline}
				· due {dateFormat.format(new Date(`${epic.deadline}T00:00`))}{/if}
		</p>
	</header>

	{#if confirmDelete}
		<form
			method="POST"
			action="?/delete"
			class="flex flex-wrap items-center justify-between gap-3 rounded-control border border-danger/40 bg-danger/8 p-3"
		>
			<p class="text-sm text-fg">Delete this epic? Its stories stay, in no epic.</p>
			<div class="flex gap-2">
				<Button size="sm" onclick={() => (confirmDelete = false)}>Cancel</Button>
				<Button size="sm" type="submit" variant="danger">Delete Epic</Button>
			</div>
		</form>
	{/if}

	<Card>
		<Progress {...epic} />
		{#if epic.description.trim()}
			<div class="mt-4">
				<ArticleBody html={epic.descriptionHtml ?? ''} label="Description" />
			</div>
		{/if}
	</Card>

	<section class="flex flex-col gap-3" aria-label="Stories">
		<h2 class="text-lg font-semibold text-fg">Stories</h2>
		{#if data.stories.length}
			<Table view={storyView} noun="stories">
				<thead>
					<tr>
						<Th sort="story">Story</Th>
						<Th sort="state">State</Th>
						<Th sort="owners" class="hidden lg:table-cell">Owners</Th>
						<Th sort="for" class="hidden md:table-cell">For</Th>
						<Th sort="points" align="right">Points</Th>
					</tr>
				</thead>
				<tbody>
					{#each storyView.shown as story (story.id)}
						<StoryRow {story} refs={data.refs} />
					{/each}
				</tbody>
			</Table>
		{:else}
			<p class="text-sm text-fg-muted">No stories in this epic yet.</p>
		{/if}
	</section>
</div>

<Dialog bind:open={editing} title="Edit Epic">
	<form
		method="POST"
		action="?/save"
		class="flex flex-col gap-4"
		use:enhance={done('Epic saved.', () => (editing = false))}
	>
		<input type="hidden" name="version" value={epic.version} />
		<EpicFields people={data.refs.people} {epic} />
		<div class="flex justify-end gap-2">
			<Button onclick={() => (editing = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>
