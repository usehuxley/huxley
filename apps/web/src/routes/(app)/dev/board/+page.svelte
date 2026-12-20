<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { deserialize } from '$app/forms';
	import { goto, invalidateAll } from '$app/navigation';
	import { page } from '$app/state';
	import { resolve } from '$app/paths';
	import { Button, Select, toast } from '@usehuxley/ui';
	import { Plus } from '@lucide/svelte';
	import { LABEL_TONES, TYPE_TONES, typeLabel } from '#lib/dev/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Story = (typeof data.stories)[number];

	// Shown at once while the move is saved.
	let moved = $state<Record<string, { stateId: string; position: number }>>({});
	let stories = $derived(data.stories.map((s) => (moved[s.id] ? { ...s, ...moved[s.id] } : s)));
	let columns = $derived(
		data.refs.states.map((state) => {
			const items = stories
				.filter((s) => s.stateId === state.id)
				.sort((a, b) => a.position - b.position);
			return {
				state,
				items,
				points: items.reduce((n, s) => n + (s.estimate ?? 0), 0)
			};
		})
	);

	const person = (id: string) => data.refs.people.find((p) => p.id === id)?.name ?? '';
	const initials = (name: string) =>
		name
			.split(/\s+/)
			.map((w) => w[0])
			.join('')
			.slice(0, 2)
			.toUpperCase();

	// ---------- dragging ----------
	let dragging = $state<Story | null>(null);
	/** Where it would land: a state, before the story at this index there. */
	let target = $state<{ stateId: string; index: number } | null>(null);

	function over(e: DragEvent, stateId: string, index: number) {
		if (!dragging) return;
		e.preventDefault();
		target = { stateId, index };
	}

	async function drop() {
		const story = dragging;
		const to = target;
		dragging = null;
		target = null;
		if (!story || !to) return;
		const column = columns
			.find((c) => c.state.id === to.stateId)!
			.items.filter((s) => s.id !== story.id);
		// The index counted the dragged story where it was: leave it out.
		const from = columns
			.find((c) => c.state.id === to.stateId)!
			.items.findIndex((s) => s.id === story.id);
		const index = from >= 0 && from < to.index ? to.index - 1 : to.index;
		const after = column[index - 1];
		const before = column[index];
		if (story.stateId === to.stateId && from === index) return;
		moved[story.id] = {
			stateId: to.stateId,
			position:
				after && before
					? (after.position + before.position) / 2
					: after
						? after.position + 1
						: before
							? before.position - 1
							: 0
		};
		const body = new FormData();
		body.set('id', story.id);
		body.set('stateId', to.stateId);
		if (after) body.set('afterId', after.id);
		if (before) body.set('beforeId', before.id);
		const response = await fetch('?/move', {
			method: 'POST',
			body,
			headers: { 'x-sveltekit-action': 'true' }
		});
		const result = deserialize(await response.text());
		if (result.type === 'failure') {
			toast.push({
				title: (result.data as { message?: string } | undefined)?.message ?? 'Could not move it.',
				tone: 'danger'
			});
		}
		await invalidateAll();
		delete moved[story.id];
	}

	// ---------- filters ----------
	function set(key: string, value: string) {
		const url = new URL(page.url.href);
		if (value) url.searchParams.set(key, value);
		else url.searchParams.delete(key);
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- the same page, new filters
		void goto(`${url.pathname}${url.search}`, { reset: false });
	}
	const any = (label: string) => ({ value: '', label });
</script>

<PageTitle title="Board · Development" />

<div class="flex min-w-0 flex-col gap-4">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Board</h1>
			<p class="mt-1 text-sm text-fg-muted">Drag stories between states, or up and down.</p>
		</div>
		{#if data.canWrite}
			<Button variant="primary" href="/dev/stories/new"><Plus size={16} /> New Story</Button>
		{/if}
	</header>

	<div class="flex flex-wrap items-center gap-2">
		<div class="w-48">
			<Select
				aria-label="Iteration"
				value={data.filter.iteration}
				onchange={(e: Event) => set('iteration', (e.currentTarget as HTMLSelectElement).value)}
				options={[
					{ value: 'all', label: 'All iterations' },
					...data.refs.iterations.map((i) => ({ value: i.id, label: i.name }))
				]}
			/>
		</div>
		{#if data.refs.epics.length}
			<div class="w-48">
				<Select
					aria-label="Epic"
					value={data.filter.epicId ?? ''}
					onchange={(e: Event) => set('epic', (e.currentTarget as HTMLSelectElement).value)}
					options={[
						any('All epics'),
						...data.refs.epics.map((x) => ({ value: x.id, label: x.name }))
					]}
				/>
			</div>
		{/if}
		<div class="w-48">
			<Select
				aria-label="For"
				value={data.filter.orgId ?? ''}
				onchange={(e: Event) => set('org', (e.currentTarget as HTMLSelectElement).value)}
				options={[any('All work'), ...data.refs.orgs.map((o) => ({ value: o.id, label: o.name }))]}
			/>
		</div>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input
				type="checkbox"
				checked={data.filter.ownerId === 'me'}
				onchange={(e: Event) =>
					set('owner', (e.currentTarget as HTMLInputElement).checked ? 'me' : '')}
			/>
			Mine
		</label>
	</div>

	<div class="-mx-3 flex gap-3 overflow-x-auto px-3 pb-2 md:-mx-4 md:px-4">
		{#each columns as column (column.state.id)}
			<section
				class="flex min-w-60 flex-1 flex-col rounded-card border bg-surface-sunken/60 {target?.stateId ===
				column.state.id
					? 'border-accent'
					: 'border-border'}"
				aria-label="{column.state.name}, {column.items.length}"
				ondragover={(e) => over(e, column.state.id, column.items.length)}
				ondrop={(e) => {
					e.preventDefault();
					void drop();
				}}
			>
				<header class="flex items-baseline justify-between gap-2 px-3 pt-3 pb-2">
					<h2 class="text-sm font-bold text-fg">
						{column.state.name}
						<span class="ml-1 font-mono text-xs font-medium text-fg-subtle">
							{column.items.length}
						</span>
					</h2>
					{#if column.points}
						<span class="text-xs text-fg-subtle tabular-nums">{column.points} pts</span>
					{/if}
				</header>
				<ol class="flex min-h-24 flex-1 flex-col gap-2 px-2 pb-2">
					{#each column.items as story, i (story.id)}
						<li
							draggable={data.canWrite}
							ondragstart={(e) => {
								dragging = story;
								e.dataTransfer?.setData('text/plain', story.id);
							}}
							ondragend={() => {
								dragging = null;
								target = null;
							}}
							ondragover={(e) => {
								if (!dragging) return;
								e.stopPropagation();
								const box = e.currentTarget.getBoundingClientRect();
								over(e, column.state.id, e.clientY < box.top + box.height / 2 ? i : i + 1);
							}}
							class="relative rounded-control border border-border bg-surface p-2.5 shadow-card {data.canWrite
								? 'cursor-grab active:cursor-grabbing'
								: ''} {dragging?.id === story.id ? 'opacity-50' : ''}"
							data-drop={target?.stateId === column.state.id
								? target.index === i
									? 'before'
									: target.index === i + 1 && i === column.items.length - 1
										? 'after'
										: undefined
								: undefined}
						>
							<a
								href={resolve('/(app)/dev/stories/[id]', { id: story.id })}
								class="text-sm font-medium text-fg hover:underline"
								draggable="false"
							>
								{story.title}
							</a>
							<div class="mt-2 flex flex-wrap items-center gap-1.5">
								<span
									class="rounded px-1.5 py-0.5 text-[10.5px] font-semibold {TYPE_TONES[
										story.storyType
									]}"
								>
									{typeLabel(story.storyType)}
								</span>
								{#each data.refs.labels.filter( (l) => story.labelIds.includes(l.id) ) as label (label.id)}
									<span
										class="rounded-full px-2 py-0.5 text-[10.5px] font-medium {LABEL_TONES[
											label.color
										] ?? LABEL_TONES.slate}"
									>
										{label.name}
									</span>
								{/each}
							</div>
							<div class="mt-2 flex items-center justify-between gap-2 text-xs text-fg-subtle">
								<span class="font-mono">{story.reference}</span>
								<span class="flex items-center gap-1.5">
									{#if story.forClient}<span class="truncate">{story.orgName}</span>{/if}
									{#if story.estimate != null}
										<span
											class="rounded bg-surface-sunken px-1.5 tabular-nums"
											title="{story.estimate} points"
										>
											{story.estimate}
										</span>
									{/if}
									{#each story.ownerIds.slice(0, 3) as id (id)}
										<span
											class="grid size-5 place-items-center rounded-full bg-accent/12 text-[9.5px] font-semibold text-accent"
											title={person(id)}
										>
											{initials(person(id))}
										</span>
									{/each}
								</span>
							</div>
						</li>
					{/each}
				</ol>
			</section>
		{/each}
	</div>
</div>

<style>
	li[data-drop]::before {
		content: '';
		position: absolute;
		left: 0;
		right: 0;
		height: 2px;
		border-radius: 1px;
		background: var(--hx-accent);
	}
	li[data-drop='before']::before {
		top: -5px;
	}
	li[data-drop='after']::before {
		bottom: -5px;
	}
</style>
