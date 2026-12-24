<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { Button, Dialog, EmptyState, Field, Input, Select, toast } from '@usehuxley/ui';
	import { ExternalLink, LayoutGrid, Link2, List, Pencil, Plus, Search } from '@lucide/svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Link = (typeof data.links)[number];

	// The view is remembered per browser; it works without storage too.
	const VIEW_KEY = 'hx-links-view';
	let view: 'cards' | 'list' = $state('cards');
	$effect.pre(() => {
		try {
			if (localStorage.getItem(VIEW_KEY) === 'list') view = 'list';
		} catch {
			// No storage: cards.
		}
	});
	function show(v: 'cards' | 'list') {
		view = v;
		try {
			localStorage.setItem(VIEW_KEY, v);
		} catch {
			// Not remembered.
		}
	}

	let query = $state('');
	let category = $state('');
	const UNCATEGORIZED = 'Other';
	let categories = $derived(
		[...new Set(data.links.map((l) => l.category).filter((c): c is string => !!c))].sort((a, b) =>
			a.localeCompare(b)
		)
	);
	let shown = $derived(
		data.links.filter((l) => {
			if (category && (l.category ?? UNCATEGORIZED) !== category) return false;
			const q = query.trim().toLowerCase();
			return (
				!q || [l.name, l.description, l.category, l.url].some((v) => v?.toLowerCase().includes(q))
			);
		})
	);
	let groups = $derived(
		[...new Set(shown.map((l) => l.category ?? UNCATEGORIZED))].map((name) => ({
			name,
			links: shown.filter((l) => (l.category ?? UNCATEGORIZED) === name)
		}))
	);
	let categoryOptions = $derived([
		{ value: '', label: 'All categories' },
		...categories.map((c) => ({ value: c, label: c })),
		...(data.links.some((l) => !l.category) ? [{ value: UNCATEGORIZED, label: UNCATEGORIZED }] : [])
	]);

	const host = (url: string) => {
		try {
			return new URL(url).host;
		} catch {
			return url;
		}
	};

	// ---------- adding and editing ----------
	let open = $state(false);
	let editing: Link | null = $state(null);
	let logo = $state('');
	let logoError = $state('');
	let confirmDelete = $state(false);

	function add() {
		editing = null;
		logo = '';
		logoError = '';
		open = true;
	}
	function edit(link: Link) {
		editing = link;
		logo = link.logo ?? '';
		logoError = '';
		confirmDelete = false;
		open = true;
	}
	function pickLogo(event: Event) {
		const file = (event.currentTarget as HTMLInputElement).files?.[0];
		if (!file) return;
		if (file.size > 200 * 1024) {
			logoError = 'That image is over 200 KB.';
			return;
		}
		const reader = new FileReader();
		reader.onload = () => {
			if (typeof reader.result !== 'string') return;
			logo = reader.result;
			logoError = '';
		};
		reader.readAsDataURL(file);
	}

	const done =
		(message: string): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				open = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Links" />

<!-- eslint-disable svelte/no-navigation-without-resolve -- links go to outside addresses -->

{#snippet logoOf(link: Link, size: string)}
	{#if link.logo}
		<img src={link.logo} alt="" class="{size} flex-none rounded-control object-contain" />
	{:else}
		<span
			class="{size} grid flex-none place-items-center rounded-control bg-accent/12 font-semibold text-accent"
			aria-hidden="true"
		>
			{link.name.trim().charAt(0).toUpperCase()}
		</span>
	{/if}
{/snippet}

{#snippet editButton(link: Link)}
	{#if data.manage}
		<button
			type="button"
			class="grid size-8 flex-none place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
			aria-label="Edit {link.name}"
			onclick={() => edit(link)}
		>
			<Pencil size={15} />
		</button>
	{/if}
{/snippet}

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Links</h1>
			<p class="mt-1 text-sm text-fg-muted">The tools and sites you use, in one place.</p>
		</div>
		{#if data.manage}
			<Button variant="primary" onclick={add}><Plus size={16} /> Add Link</Button>
		{/if}
	</header>

	{#if data.links.length === 0}
		<EmptyState
			title="No links yet"
			description={data.manage
				? 'Add the tools your team uses, so everyone can find them.'
				: 'Links added for your teams show up here.'}
		>
			{#snippet icon()}<Link2 size={20} />{/snippet}
		</EmptyState>
	{:else}
		<div class="flex flex-wrap items-center gap-2">
			<label class="relative min-w-0 flex-1 sm:max-w-xs">
				<span class="sr-only">Search links</span>
				<Search
					size={16}
					class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-subtle"
				/>
				<input
					type="search"
					bind:value={query}
					placeholder="Search links"
					class="h-9 w-full rounded-control border border-border bg-bg pr-2.5 pl-8 text-sm text-fg placeholder:text-fg-subtle"
				/>
			</label>
			{#if categoryOptions.length > 2}
				<div class="w-48">
					<Select
						id="links-category"
						aria-label="Category"
						options={categoryOptions}
						bind:value={category}
					/>
				</div>
			{/if}
			<div
				class="ml-auto flex rounded-control border border-border bg-surface p-0.5"
				role="group"
				aria-label="View"
			>
				<button
					type="button"
					class="flex h-8 items-center gap-1.5 rounded-[5px] px-2.5 text-sm {view === 'cards'
						? 'bg-bg text-fg shadow-sm'
						: 'text-fg-muted hover:text-fg'}"
					aria-pressed={view === 'cards'}
					onclick={() => show('cards')}
				>
					<LayoutGrid size={15} /> Cards
				</button>
				<button
					type="button"
					class="flex h-8 items-center gap-1.5 rounded-[5px] px-2.5 text-sm {view === 'list'
						? 'bg-bg text-fg shadow-sm'
						: 'text-fg-muted hover:text-fg'}"
					aria-pressed={view === 'list'}
					onclick={() => show('list')}
				>
					<List size={15} /> List
				</button>
			</div>
		</div>

		{#if shown.length === 0}
			<p class="text-sm text-fg-muted">No links match.</p>
		{:else if view === 'cards'}
			{#each groups as group (group.name)}
				<section class="flex flex-col gap-3" aria-label={group.name}>
					<h2 class="text-sm font-semibold tracking-wide text-fg-muted uppercase">{group.name}</h2>
					<ul class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4">
						{#each group.links as link (link.id)}
							<li
								class="group relative flex items-start gap-3 rounded-card border border-border bg-surface p-4 hover:border-border-strong"
							>
								{@render logoOf(link, 'size-10 text-lg')}
								<div class="min-w-0 flex-1">
									<a
										href={link.url}
										target="_blank"
										rel="noopener noreferrer"
										class="font-medium text-fg after:absolute after:inset-0 after:content-['']"
									>
										{link.name}
									</a>
									<p class="truncate text-xs text-fg-subtle">{host(link.url)}</p>
									{#if link.description}
										<p class="mt-1.5 line-clamp-2 text-sm text-fg-muted">{link.description}</p>
									{/if}
								</div>
								<div class="relative z-10 flex items-center gap-0.5">
									{@render editButton(link)}
								</div>
							</li>
						{/each}
					</ul>
				</section>
			{/each}
		{:else}
			<div class="overflow-x-auto rounded-card border border-border bg-surface">
				<table class="w-full text-sm">
					<thead class="border-b border-border text-left text-xs text-fg-muted">
						<tr>
							<th class="px-4 py-2.5 font-medium">Name</th>
							<th class="hidden px-4 py-2.5 font-medium md:table-cell">Description</th>
							<th class="px-4 py-2.5 font-medium">Category</th>
							{#if data.manage}<th class="w-px px-2 py-2.5">
									<span class="sr-only">Edit</span>
								</th>{/if}
						</tr>
					</thead>
					<tbody>
						{#each shown as link (link.id)}
							<tr class="border-b border-border last:border-0 hover:bg-surface-sunken/60">
								<td class="px-4 py-2.5">
									<div class="flex items-center gap-2.5">
										{@render logoOf(link, 'size-7 text-sm')}
										<div class="min-w-0">
											<a
												href={link.url}
												target="_blank"
												rel="noopener noreferrer"
												class="inline-flex items-center gap-1 font-medium text-fg hover:underline"
											>
												{link.name}
												<ExternalLink size={12} class="text-fg-subtle" />
											</a>
											<p class="truncate text-xs text-fg-subtle">{host(link.url)}</p>
										</div>
									</div>
								</td>
								<td class="hidden px-4 py-2.5 text-fg-muted md:table-cell">
									{link.description ?? ''}
								</td>
								<td class="px-4 py-2.5 text-fg-muted">{link.category ?? ''}</td>
								{#if data.manage}<td class="px-2 py-1.5">{@render editButton(link)}</td>{/if}
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	{/if}
</div>

{#if data.manage}
	<Dialog bind:open title={editing ? 'Edit Link' : 'Add Link'}>
		{#key editing}
			<form
				method="POST"
				action="?/save"
				class="flex flex-col gap-4"
				use:enhance={done(editing ? 'Link saved.' : 'Link added.')}
			>
				{#if editing}
					<input type="hidden" name="id" value={editing.id} />
					<input type="hidden" name="version" value={editing.version} />
				{/if}
				<input type="hidden" name="logo" value={logo} />
				<Field label="Name" for="link-name" required>
					<Input id="link-name" name="name" required maxlength={100} value={editing?.name ?? ''} />
				</Field>
				<Field label="URL" for="link-url" required>
					<Input
						id="link-url"
						name="url"
						type="url"
						required
						maxlength={2000}
						placeholder="https://"
						value={editing?.url ?? ''}
					/>
				</Field>
				<Field label="Description" for="link-description">
					<Input
						id="link-description"
						name="description"
						maxlength={500}
						value={editing?.description ?? ''}
					/>
				</Field>
				<Field label="Category" for="link-category" hint="Links are grouped by it.">
					<Input
						id="link-category"
						name="category"
						maxlength={50}
						list="link-categories"
						value={editing?.category ?? ''}
					/>
					<datalist id="link-categories">
						{#each categories as c (c)}<option value={c}></option>{/each}
					</datalist>
				</Field>
				<Field
					label="Logo"
					for="link-logo"
					hint="A PNG, JPEG, WebP or SVG image up to 200 KB."
					error={logoError}
				>
					<div class="flex items-center gap-3">
						{#if logo}
							<img src={logo} alt="Logo preview" class="size-10 rounded-control object-contain" />
						{/if}
						<input
							id="link-logo"
							type="file"
							accept="image/png,image/jpeg,image/webp,image/svg+xml"
							class="min-w-0 text-sm text-fg"
							onchange={pickLogo}
						/>
						{#if logo}
							<Button size="sm" variant="ghost" onclick={() => (logo = '')}>Remove</Button>
						{/if}
					</div>
				</Field>
				{#if data.teams.length}
					<fieldset class="flex flex-col gap-2">
						<legend class="mb-1 text-sm font-medium text-fg">Shown To</legend>
						<p class="text-xs text-fg-muted">Pick teams to show it only to them. None: everyone.</p>
						<div class="grid max-h-40 gap-1.5 overflow-y-auto sm:grid-cols-2">
							{#each data.teams as team (team.id)}
								<label class="flex items-center gap-2 text-sm text-fg">
									<input
										type="checkbox"
										name="team"
										value={team.id}
										checked={editing?.audienceTeams.includes(team.id) ?? false}
									/>
									{team.name}
								</label>
							{/each}
						</div>
					</fieldset>
				{/if}
				<div class="flex items-center justify-end gap-2">
					{#if editing}
						<Button
							variant="danger"
							class="mr-auto"
							onclick={() => (confirmDelete = true)}
							aria-label="Delete {editing.name}"
						>
							Delete
						</Button>
					{/if}
					<Button onclick={() => (open = false)}>Cancel</Button>
					<Button type="submit" variant="primary">{editing ? 'Save' : 'Add Link'}</Button>
				</div>
			</form>
			{#if editing && confirmDelete}
				<form
					method="POST"
					action="?/delete"
					class="mt-4 flex items-center justify-between gap-3 rounded-control border border-danger/40 bg-danger/8 p-3"
					use:enhance={done('Link deleted.')}
				>
					<input type="hidden" name="id" value={editing.id} />
					<p class="text-sm text-fg">Delete {editing.name} for everyone?</p>
					<Button type="submit" variant="danger" size="sm">Delete Link</Button>
				</form>
			{/if}
		{/key}
	</Dialog>
{/if}
