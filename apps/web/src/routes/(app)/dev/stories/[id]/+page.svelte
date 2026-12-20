<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArticleBody, Button, Card, Select, toast } from '@usehuxley/ui';
	import { Archive, ArchiveRestore, Check, Copy, GitBranch, Pencil, Trash2 } from '@lucide/svelte';
	import StoryFields from '#lib/dev/StoryFields.svelte';
	import StoryComments from '#lib/dev/StoryComments.svelte';
	import StoryFiles from '#lib/dev/StoryFiles.svelte';
	import StoryGit from '#lib/dev/StoryGit.svelte';
	import StoryLinks from '#lib/dev/StoryLinks.svelte';
	import StoryTasks from '#lib/dev/StoryTasks.svelte';
	import StoryTime from '#lib/dev/StoryTime.svelte';
	import { LABEL_TONES, TYPE_TONES, typeLabel } from '#lib/dev/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let story = $derived(data.story);
	let editing = $state(false);
	let confirmDelete = $state(false);
	let copied = $state(false);

	const person = (id?: string | null) =>
		(id && data.refs.people.find((p) => p.id === id)?.name) || null;
	let owners = $derived(story.ownerIds.map(person).filter(Boolean));
	let labels = $derived(data.refs.labels.filter((l) => story.labelIds.includes(l.id)));

	// The branch Git linking recognises: dev-<n>/<slug of the title>.
	let branch = $derived.by(() => {
		const slug = story.title
			.toLowerCase()
			.replace(/[^a-z0-9]+/g, '-')
			.replace(/^-|-$/g, '')
			.slice(0, 40)
			.replace(/-$/, '');
		return `dev-${story.number}/${slug}`;
	});
	async function copyBranch() {
		try {
			await navigator.clipboard.writeText(branch);
			copied = true;
			setTimeout(() => (copied = false), 1500);
		} catch {
			toast.push({ title: 'Could not copy it.', tone: 'danger' });
		}
	}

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
	const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
</script>

<PageTitle title={`${story.reference} ${story.title} · Development`} />

{#snippet fact(label: string, value: string | null | undefined)}
	<div class="flex flex-col gap-0.5">
		<dt class="text-xs text-fg-muted">{label}</dt>
		<dd class="text-sm text-fg">{value || '—'}</dd>
	</div>
{/snippet}

<div class="flex flex-col gap-5">
	<header class="flex flex-col gap-2">
		<a href={resolve('/(app)/dev/stories')} class="text-sm text-fg-muted hover:text-fg">
			← Stories
		</a>
		<div class="flex flex-wrap items-center gap-2">
			<span class="rounded px-1.5 py-0.5 text-xs font-semibold {TYPE_TONES[story.storyType] ?? ''}">
				{typeLabel(story.storyType)}
			</span>
			<span class="font-mono text-sm text-fg-muted">{story.reference}</span>
			{#if story.archived}
				<span class="rounded bg-surface-sunken px-1.5 py-0.5 text-xs text-fg-muted">Archived</span>
			{/if}
		</div>
		<h1 class="text-2xl font-semibold text-fg">{story.title}</h1>
	</header>

	{#if form && 'message' in form && form.message}
		<p class="text-sm text-danger" role="alert">{form.message}</p>
	{/if}

	{#if editing}
		<Card>
			<form
				method="POST"
				action="?/save"
				class="flex flex-col gap-5"
				use:enhance={done('Story saved.', () => (editing = false))}
			>
				<input type="hidden" name="version" value={story.version} />
				<StoryFields
					refs={data.refs}
					story={{ ...story, estimate: story.estimate ?? null }}
					errors={form && 'errors' in form ? form.errors : {}}
				/>
				<div class="flex justify-end gap-2">
					<Button onclick={() => (editing = false)}>Cancel</Button>
					<Button type="submit" variant="primary">Save</Button>
				</div>
			</form>
		</Card>
	{:else}
		<div class="grid gap-5 lg:grid-cols-[1fr_18rem]">
			<div class="flex min-w-0 flex-col gap-5">
				<Card>
					{#if story.description.trim()}
						<ArticleBody html={story.descriptionHtml ?? ''} label="Description" />
					{:else}
						<p class="text-sm text-fg-muted">No description.</p>
					{/if}
				</Card>
				<Card>
					<div class="flex flex-col gap-6">
						<StoryTasks tasks={data.tasks} canWrite={data.canWrite} />
						<StoryLinks links={data.links} canWrite={data.canWrite} />
						<StoryGit links={data.git} />
						<StoryTime
							time={data.time}
							workTypes={data.workTypes}
							userId={data.userId}
							canWrite={data.canWrite}
							billable={story.billable}
						/>
						<StoryFiles attachments={data.attachments} canWrite={data.canWrite} />
					</div>
				</Card>
				<StoryComments
					comments={data.comments}
					people={data.refs.people}
					userId={data.userId}
					canWrite={data.canWrite}
				/>
			</div>
			<aside class="flex flex-col gap-4">
				{#if data.canWrite}
					<form method="POST" action="?/move" use:enhance={done('Story moved.')}>
						<label class="mb-1 block text-xs text-fg-muted" for="story-move">State</label>
						<Select
							id="story-move"
							name="stateId"
							value={story.stateId}
							onchange={(e: Event) => (e.currentTarget as HTMLSelectElement).form?.requestSubmit()}
							options={data.refs.states.map((s) => ({ value: s.id, label: s.name }))}
						/>
					</form>
				{/if}
				<dl class="grid grid-cols-2 gap-3 rounded-card border border-border bg-surface p-4">
					{#if !data.canWrite}{@render fact('State', story.stateName)}{/if}
					{@render fact('For', story.forClient ? story.orgName : 'Internal')}
					{@render fact('Estimate', story.estimate == null ? null : `${story.estimate} points`)}
					{@render fact('Epic', story.epicName)}
					{@render fact('Iteration', story.iterationName)}
					{@render fact('Owners', owners.join(', '))}
					{@render fact('Requester', person(story.requesterUserId))}
					{@render fact(
						'Deadline',
						story.deadline ? dateFormat.format(new Date(`${story.deadline}T00:00`)) : null
					)}
					{#if story.forClient}{@render fact('Billable', story.billable ? 'Yes' : 'No')}{/if}
				</dl>
				{#if labels.length}
					<div class="flex flex-wrap gap-1.5" aria-label="Labels">
						{#each labels as label (label.id)}
							<span
								class="rounded-full px-2.5 py-1 text-xs font-medium {LABEL_TONES[label.color] ??
									LABEL_TONES.slate}"
							>
								{label.name}
							</span>
						{/each}
					</div>
				{/if}
				<div class="rounded-card border border-border bg-surface p-4">
					<p class="mb-1.5 flex items-center gap-1.5 text-xs text-fg-muted">
						<GitBranch size={13} /> Branch
					</p>
					<div class="flex items-center gap-2">
						<code class="min-w-0 flex-1 truncate font-mono text-xs text-fg">{branch}</code>
						<button
							type="button"
							class="grid size-7 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
							aria-label="Copy branch name"
							onclick={copyBranch}
						>
							{#if copied}<Check size={14} />{:else}<Copy size={14} />{/if}
						</button>
					</div>
				</div>
				{#if data.canWrite}
					<div class="flex flex-wrap gap-2">
						<Button onclick={() => (editing = true)}><Pencil size={15} /> Edit</Button>
						<form
							method="POST"
							action="?/archive"
							use:enhance={done(story.archived ? 'Story restored.' : 'Story archived.')}
						>
							<input type="hidden" name="archived" value={String(!story.archived)} />
							<Button type="submit">
								{#if story.archived}<ArchiveRestore size={15} /> Restore{:else}<Archive size={15} />
									Archive{/if}
							</Button>
						</form>
						<Button variant="ghost" onclick={() => (confirmDelete = true)}>
							<Trash2 size={15} /> Delete
						</Button>
					</div>
					{#if confirmDelete}
						<form
							method="POST"
							action="?/delete"
							class="flex flex-col gap-2 rounded-control border border-danger/40 bg-danger/8 p-3"
						>
							<p class="text-sm text-fg">
								Delete {story.reference} for good? Archive it to keep it.
							</p>
							<div class="flex gap-2">
								<Button size="sm" onclick={() => (confirmDelete = false)}>Cancel</Button>
								<Button size="sm" type="submit" variant="danger">Delete Story</Button>
							</div>
						</form>
					{/if}
				{/if}
			</aside>
		</div>
	{/if}
</div>
