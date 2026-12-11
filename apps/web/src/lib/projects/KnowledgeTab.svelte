<!--
	An engine project's knowledge pages: markdown kept with the project, the
	context for the assistant that builds things in it. The pages are listed
	on the left (drag them, or use the arrows, to reorder); the open one is
	written in the markdown editor, previewed or both, and saved with Save.

	A page saved elsewhere since it was opened can't be overwritten: Save
	says so and offers Reload, and the text that wasn't saved stays to copy.
	Leaving the page (another page, another tab, a link) with changes that
	aren't saved asks first.
-->
<script lang="ts">
	import { applyAction, enhance } from '$app/forms';
	import { beforeNavigate, goto, refreshAll } from '$app/navigation';
	import { page as app } from '$app/state';
	import { tick, untrack } from 'svelte';
	import { ArticleBody, Button, CodeEditor, Dialog, Field, Input } from '@usehuxley/ui';
	import {
		ArrowDown,
		ArrowUp,
		Check,
		Copy,
		FileText,
		GripVertical,
		Pencil,
		Plus,
		Trash2
	} from '@lucide/svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { components } from '@usehuxley/api-client';

	type Summary = components['schemas']['EngineProjectPageSummary'];
	type Full = components['schemas']['EngineProjectPage'];

	let {
		projectId,
		pages,
		current,
		missing = null,
		canEdit,
		readOnlyNote = null
	}: {
		projectId: string;
		pages: Summary[];
		current: Full | null;
		/** A `?page=` that isn't there (any more). */
		missing?: string | null;
		canEdit: boolean;
		/** Why the pages can't be changed, if they can't. */
		readOnlyNote?: string | null;
	} = $props();

	const hrefOf = (slug?: string) =>
		slug ? `?tab=knowledge&page=${encodeURIComponent(slug)}` : '?tab=knowledge';

	// ---- The open page ----

	/** Which saved page is shown: its text starts again when this changes. */
	let shown = $derived(current ? `${current.slug}:${current.revision}` : '');
	let body = $derived.by(() => {
		void shown;
		return untrack(() => current?.body ?? '');
	});
	let unsaved = $derived(canEdit && !!current && body !== current.body);

	type View = 'write' | 'split' | 'preview';
	let view = $state<View>(untrack(() => (canEdit ? 'write' : 'preview')));
	let html = $state('');
	let rendering = $state(false);
	// The preview follows the text (a moment after typing stops).
	async function render(text: string) {
		rendering = true;
		try {
			const res = await fetch(`/engine/projects/${projectId}/preview`, {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ body: text })
			});
			html = res.ok ? ((await res.json()) as { html: string }).html : '';
		} finally {
			rendering = false;
		}
	}
	$effect(() => {
		if (view === 'write' && canEdit) return;
		const text = body;
		const wait = untrack(() => (html ? 250 : 0));
		const timer = setTimeout(() => void render(text), wait);
		return () => clearTimeout(timer);
	});

	// ---- Saving, and a page saved elsewhere meanwhile ----

	let saveForm = $state<HTMLFormElement>();
	let saving = $state(false);
	/** Save was refused: the page is at this revision now. */
	let conflict = $state<number | null>(null);
	/** The text that wasn't saved, kept to copy after Reload. */
	let rescued = $state<string | null>(null);
	let copied = $state(false);
	let slug = $derived(current?.slug ?? null);
	$effect(() => {
		// Another page: what was kept for the last one goes.
		void slug;
		untrack(() => {
			conflict = null;
			rescued = null;
		});
	});

	async function reload() {
		rescued = body;
		conflict = null;
		await refreshAll();
	}
	async function copyRescued() {
		if (rescued === null) return;
		await navigator.clipboard.writeText(rescued);
		copied = true;
		setTimeout(() => (copied = false), 1500);
	}

	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && canEdit && current) {
			e.preventDefault();
			if (unsaved && !saving) saveForm?.requestSubmit();
		}
	}

	// ---- Leaving with changes that aren't saved ----

	let leaveTo = $state<URL | null>(null);
	let leaving = false;
	/** Whether going to `url` keeps this page open (same page, same tab). */
	function staysHere(url: URL): boolean {
		return (
			url.pathname === app.url.pathname &&
			url.searchParams.get('tab') === 'knowledge' &&
			(url.searchParams.get('page') ?? pages[0]?.slug) === current?.slug
		);
	}
	beforeNavigate((nav) => {
		if (!unsaved || leaving) return;
		if (nav.type === 'leave') {
			// Closing or reloading the browser tab: the browser asks.
			nav.cancel();
			return;
		}
		if (!nav.to || staysHere(nav.to.url)) return;
		nav.cancel();
		leaveTo = nav.to.url;
	});
	async function go(url: string | URL, replace = false, refresh = false) {
		leaving = true;
		try {
			// eslint-disable-next-line svelte/no-navigation-without-resolve -- this page's own address
			await goto(url, { replace, reset: false, refreshAll: refresh });
		} finally {
			leaving = false;
		}
	}
	async function discardAndLeave() {
		const to = leaveTo;
		leaveTo = null;
		if (to) await go(to);
	}

	// ---- Order ----

	let order = $derived(pages.map((p) => p.slug));
	let ordered = $derived(
		order.map((slug) => pages.find((p) => p.slug === slug)).filter((p) => p !== undefined)
	);
	let orderForm = $state<HTMLFormElement>();
	async function reorder(next: string[]) {
		order = next;
		await tick();
		orderForm?.requestSubmit();
	}
	function move(slug: string, by: number) {
		const at = order.indexOf(slug);
		const to = at + by;
		if (at < 0 || to < 0 || to >= order.length) return;
		const next = [...order];
		next.splice(at, 1);
		next.splice(to, 0, slug);
		void reorder(next);
	}
	let dragging = $state<string | null>(null);
	let dropAt = $state<string | null>(null);
	function drop(target: string) {
		const from = dragging;
		dragging = null;
		dropAt = null;
		if (!from || from === target) return;
		const next = order.filter((s) => s !== from);
		next.splice(
			next.indexOf(target) + (order.indexOf(from) < order.indexOf(target) ? 1 : 0),
			0,
			from
		);
		void reorder(next);
	}

	// ---- New, Rename and Delete ----

	let newOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let renameTitle = $state('');
	let renameSlug = $state('');
	function startRename() {
		renameTitle = current?.title ?? '';
		renameSlug = current?.slug ?? '';
		renameOpen = true;
	}

	const tabClass = (on: boolean) =>
		`rounded-control px-2.5 py-1 text-[13px] ${on ? 'bg-surface-sunken font-semibold text-fg' : 'text-fg-muted hover:text-fg'}`;
</script>

<svelte:window {onkeydown} />

<!-- What reordering submits. -->
<form
	bind:this={orderForm}
	method="POST"
	action="?/reorderPages"
	class="hidden"
	use:enhance={() =>
		async ({ result, update }) => {
			await update({ reset: false, navigate: false });
			// Refused: back to the order that's saved.
			if (result.type !== 'success') await refreshAll();
		}}
>
	{#each order as slug (slug)}<input type="hidden" name="slug" value={slug} />{/each}
</form>

{#if readOnlyNote}
	<p class="mb-3 text-[13px] text-fg-muted">{readOnlyNote}</p>
{/if}

<div class="flex flex-col gap-4 md:flex-row md:items-start">
	<nav class="flex shrink-0 flex-col gap-2 md:w-64" aria-label="Knowledge pages">
		{#if canEdit}
			<Button size="sm" onclick={() => (newOpen = true)}>
				<Plus size={14} /> New Page
			</Button>
		{/if}
		{#if ordered.length}
			<ol class="flex flex-col gap-0.5" aria-label="Pages">
				{#each ordered as p, i (p.slug)}
					<li
						class="group flex items-center gap-1 rounded-control {p.slug === current?.slug
							? 'bg-surface-sunken'
							: 'hover:bg-surface-sunken'} {dropAt === p.slug ? 'ring-2 ring-accent' : ''}"
						draggable={canEdit}
						ondragstart={(e) => {
							dragging = p.slug;
							e.dataTransfer?.setData('text/plain', p.slug);
						}}
						ondragover={(e) => {
							if (!dragging) return;
							e.preventDefault();
							dropAt = p.slug;
						}}
						ondragleave={() => {
							if (dropAt === p.slug) dropAt = null;
						}}
						ondrop={(e) => {
							e.preventDefault();
							drop(p.slug);
						}}
						ondragend={() => {
							dragging = null;
							dropAt = null;
						}}
						data-slug={p.slug}
					>
						{#if canEdit}
							<GripVertical
								size={14}
								class="ml-1 shrink-0 cursor-grab text-fg-subtle"
								aria-hidden="true"
							/>
						{/if}
						<!-- eslint-disable svelte/no-navigation-without-resolve -- this page's own address -->
						<a
							href={hrefOf(p.slug)}
							class="flex min-w-0 flex-1 items-center gap-2 px-2 py-1.5 text-[13px] {p.slug ===
							current?.slug
								? 'font-semibold text-fg'
								: 'text-fg-muted'}"
							aria-current={p.slug === current?.slug ? 'page' : undefined}
							data-sveltekit-noscroll
						>
							<FileText size={14} class="shrink-0 text-fg-subtle" aria-hidden="true" />
							<span class="truncate">{p.title}</span>
						</a>
						<!-- eslint-enable svelte/no-navigation-without-resolve -->
						{#if canEdit && ordered.length > 1}
							<span
								class="flex shrink-0 opacity-60 group-focus-within:opacity-100 group-hover:opacity-100"
							>
								<button
									type="button"
									class="grid size-6 place-items-center rounded-control text-fg-subtle hover:text-fg disabled:opacity-30"
									aria-label="Move {p.title} up"
									disabled={i === 0}
									onclick={() => move(p.slug, -1)}
								>
									<ArrowUp size={13} />
								</button>
								<button
									type="button"
									class="grid size-6 place-items-center rounded-control text-fg-subtle hover:text-fg disabled:opacity-30"
									aria-label="Move {p.title} down"
									disabled={i === ordered.length - 1}
									onclick={() => move(p.slug, 1)}
								>
									<ArrowDown size={13} />
								</button>
							</span>
						{/if}
					</li>
				{/each}
			</ol>
		{/if}
	</nav>

	<section class="min-w-0 flex-1" aria-label="Page">
		{#if missing}
			<p class="mb-3 text-[13px] text-fg-muted" role="status">
				There's no page “{missing}” in this project any more.
			</p>
		{/if}
		{#if current}
			<div class="flex flex-wrap items-center gap-2 pb-3">
				<h2 class="text-lg font-bold text-fg">{current.title}</h2>
				<span class="font-mono text-xs text-fg-subtle">{current.slug}</span>
				<div class="ml-auto flex flex-wrap items-center gap-1.5">
					<div class="flex gap-0.5" role="group" aria-label="View">
						{#if canEdit}
							<button
								type="button"
								class={tabClass(view === 'write')}
								aria-pressed={view === 'write'}
								onclick={() => (view = 'write')}
							>
								Write
							</button>
							<button
								type="button"
								class={tabClass(view === 'split')}
								aria-pressed={view === 'split'}
								onclick={() => (view = 'split')}
							>
								Split
							</button>
						{/if}
						<button
							type="button"
							class={tabClass(view === 'preview')}
							aria-pressed={view === 'preview'}
							onclick={() => (view = 'preview')}
						>
							Preview
						</button>
					</div>
					{#if canEdit}
						<Button
							size="sm"
							variant="ghost"
							onclick={startRename}
							disabled={unsaved}
							title={unsaved ? 'Save or discard your changes first.' : undefined}
						>
							<Pencil size={14} /> Rename…
						</Button>
						<Button size="sm" variant="ghost" onclick={() => (deleteOpen = true)}>
							<Trash2 size={14} /> Delete…
						</Button>
						<form
							bind:this={saveForm}
							method="POST"
							action="?/savePage"
							use:enhance={() => {
								saving = true;
								return async ({ result, update }) => {
									saving = false;
									if (result.type === 'failure' && result.data?.conflict) {
										conflict = Number(result.data.currentRevision);
										return;
									}
									await update({ reset: false, navigate: false });
								};
							}}
						>
							<input type="hidden" name="slug" value={current.slug} />
							<input type="hidden" name="revision" value={current.revision} />
							<input type="hidden" name="body" value={body} />
							<Button
								type="submit"
								size="sm"
								variant={unsaved ? 'primary' : 'secondary'}
								disabled={!unsaved || saving || conflict !== null}
							>
								{#if unsaved}Save{:else}<Check size={14} /> Saved{/if}
							</Button>
						</form>
					{/if}
				</div>
			</div>

			{#if conflict !== null}
				<div
					class="mb-3 flex flex-wrap items-center gap-3 rounded-card border border-danger/40 bg-danger/10 px-3 py-2 text-[13px] text-fg"
					role="alert"
				>
					<span class="min-w-0 flex-1">
						<span class="font-semibold">Someone else saved this page since you opened it.</span>
						Your changes aren't saved. Reload to get the latest; your text stays here to copy.
					</span>
					<Button size="sm" variant="primary" onclick={reload}>Reload</Button>
				</div>
			{/if}
			{#if rescued !== null && rescued !== body}
				<details class="mb-3 rounded-card border border-border bg-surface" open>
					<summary class="cursor-pointer px-3 py-2 text-[13px] font-semibold text-fg">
						Your text that wasn't saved
					</summary>
					<div class="flex flex-col gap-2 px-3 pb-3">
						<CodeEditor
							label="Your text that wasn't saved"
							language="markdown"
							value={rescued}
							readonly
							lines={10}
						/>
						<div class="flex gap-2">
							<Button size="sm" variant="secondary" onclick={copyRescued}>
								{#if copied}<Check size={14} /> Copied{:else}<Copy size={14} /> Copy{/if}
							</Button>
							<Button size="sm" variant="ghost" onclick={() => (rescued = null)}>Dismiss</Button>
						</div>
					</div>
				</details>
			{/if}

			<div class="grid gap-3 {view === 'split' ? 'lg:grid-cols-2' : ''}">
				{#if view !== 'preview' && canEdit}
					<CodeEditor
						id="knowledge-body"
						label="Markdown"
						language="markdown"
						lines={28}
						minLines={16}
						bind:value={body}
						placeholder="Markdown: what the assistant should know about this project. # headings, **bold**, `code`, lists and [links](https://…)"
					/>
				{/if}
				{#if view !== 'write' || !canEdit}
					<div
						class="min-h-40 rounded-control border border-border bg-surface px-4 py-3"
						aria-busy={rendering}
						aria-label="Preview"
						role="region"
					>
						{#if body.trim() === ''}
							<p class="text-sm text-fg-muted">This page is empty.</p>
						{:else}
							<ArticleBody {html} label="Preview of {current.title}" />
						{/if}
					</div>
				{/if}
			</div>
			<p class="pt-2 text-[12px] text-fg-subtle">
				Revision {current.revision} · saved {ago(current.updatedAt)}{current.updatedByName
					? ` by ${current.updatedByName}`
					: ''}
			</p>
		{:else if !pages.length}
			<div class="rounded-card border border-dashed border-border px-6 py-10 text-center">
				<p class="text-sm font-semibold text-fg">No knowledge pages yet</p>
				<p class="mx-auto mt-1 max-w-md text-[13px] text-fg-muted">
					Keep notes here for the assistant that builds things in this project: what it's for,
					conventions to follow, systems it talks to.
				</p>
			</div>
		{/if}
	</section>
</div>

<Dialog bind:open={newOpen} title="New page">
	<form
		method="POST"
		action="?/newPage"
		id="new-page-form"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				if (result.type !== 'success') return update({ reset: false, navigate: false });
				newOpen = false;
				await applyAction(result);
				const made = result.data?.pageSlug;
				await go(hrefOf(typeof made === 'string' ? made : undefined), false, true);
			}}
	>
		<NameKeyFields
			nameLabel="Title"
			nameField="title"
			keyLabel="Slug"
			keyField="slug"
			idPrefix="new-page-"
			hint="The page's address. Made from the title until you change it."
		/>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (newOpen = false)}>Cancel</Button>
		<Button type="submit" form="new-page-form" variant="primary">Create</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={renameOpen} title="Rename page">
	<form
		method="POST"
		action="?/renamePage"
		id="rename-page-form"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				if (result.type !== 'success') return update({ reset: false, navigate: false });
				renameOpen = false;
				await applyAction(result);
				const renamed = result.data?.pageSlug;
				await go(hrefOf(typeof renamed === 'string' ? renamed : undefined), true, true);
			}}
	>
		<input type="hidden" name="slug" value={current?.slug ?? ''} />
		<input type="hidden" name="revision" value={current?.revision ?? 0} />
		<Field label="Title" for="rename-page-title">
			<Input
				id="rename-page-title"
				name="title"
				required
				maxlength={200}
				autocomplete="off"
				bind:value={renameTitle}
			/>
		</Field>
		<Field label="Slug" for="rename-page-slug" hint="The page's address.">
			<Input
				id="rename-page-slug"
				name="newSlug"
				class="font-mono"
				required
				pattern="[a-z][a-z0-9\-]*"
				maxlength={64}
				autocomplete="off"
				spellcheck="false"
				bind:value={renameSlug}
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (renameOpen = false)}>Cancel</Button>
		<Button type="submit" form="rename-page-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={deleteOpen} title="Delete {current?.title ?? 'page'}?">
	<form
		method="POST"
		action="?/deletePage"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				if (result.type !== 'success') return update({ reset: false, navigate: false });
				deleteOpen = false;
				await applyAction(result);
				await go(hrefOf(), true, true);
			}}
	>
		<input type="hidden" name="slug" value={current?.slug ?? ''} />
		<p class="text-sm text-fg">The page and its text are deleted. This can't be undone.</p>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (deleteOpen = false)}>Cancel</Button>
			<Button type="submit" variant="danger">Delete Page</Button>
		</div>
	</form>
</Dialog>

<Dialog
	bind:open={() => leaveTo !== null, (open) => !open && (leaveTo = null)}
	title="Discard your changes?"
	description="This page has changes that aren't saved."
>
	<div class="flex justify-end gap-2">
		<Button variant="ghost" onclick={() => (leaveTo = null)}>Keep Editing</Button>
		<Button variant="danger" onclick={discardAndLeave}>Discard Changes</Button>
	</div>
</Dialog>
