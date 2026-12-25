<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Dialog, Field, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let c = $derived(data.control);
	let removing = $state(false);

	// Mappings by framework version, in the order the API gives (current first).
	let groups = $derived.by(() => {
		const out: {
			key: string;
			name: string;
			version: string;
			current: boolean;
			items: typeof c.mappings;
		}[] = [];
		for (const m of c.mappings) {
			let g = out.find((x) => x.key === m.versionId);
			if (!g) {
				g = {
					key: m.versionId,
					name: m.frameworkName,
					version: m.version,
					current: m.current,
					items: []
				};
				out.push(g);
			}
			g.items.push(m);
		}
		return out;
	});
</script>

<PageTitle title={`${c.ref} · Controls`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/compliance/controls')} class="text-sm text-fg-muted hover:text-fg">
				Controls
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				<span class="font-mono">{c.ref}</span>
				{c.name}
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Mapped to {c.mappings.length} requirement{c.mappings.length === 1 ? '' : 's'} in
				{c.frameworks.length} framework{c.frameworks.length === 1 ? '' : 's'}.
				{#if !c.active}<Badge>Inactive</Badge>{/if}
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="danger" onclick={() => (removing = true)}>Delete</Button>
			</div>
		{/if}
	</div>

	{#if data.canManage}
		<Card title="Details">
			<form method="POST" action="?/save" class="grid gap-3 sm:grid-cols-3" use:enhance={toasted()}>
				<input type="hidden" name="version" value={c.version} />
				<Field label="Ref" for="ref">
					<Input id="ref" name="ref" required maxlength={40} value={c.ref} />
				</Field>
				<Field label="Name" for="name" class="sm:col-span-2">
					<Input id="name" name="name" required maxlength={200} value={c.name} />
				</Field>
				<Field label="Category" for="category">
					<Input id="category" name="category" maxlength={100} value={c.category ?? ''} />
				</Field>
				<div class="flex items-end pb-2 sm:col-span-2">
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" name="active" checked={c.active} /> Active
					</label>
				</div>
				<Field label="Description" for="description" class="sm:col-span-3">
					<textarea
						id="description"
						name="description"
						rows="4"
						maxlength={10000}
						class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
						>{c.description ?? ''}</textarea
					>
				</Field>
				<div class="sm:col-span-3"><Button type="submit" variant="primary">Save</Button></div>
			</form>
		</Card>
	{:else if c.description}
		<Card title="Description">
			<p class="text-sm whitespace-pre-line text-fg">{c.description}</p>
		</Card>
	{/if}

	<Card title="Requirements It Meets">
		{#if groups.length === 0}
			<p class="text-sm text-fg-muted">Not mapped to any requirement yet.</p>
		{/if}
		{#each groups as g (g.key)}
			<section class="mb-4 last:mb-0" aria-label="{g.name} {g.version}">
				<h3 class="mb-1 text-sm font-semibold text-fg">
					{g.name}
					<span class="font-normal text-fg-muted">{g.version}</span>
					{#if !g.current}<Badge tone="warning">Older version</Badge>{/if}
				</h3>
				<ul class="divide-y divide-border">
					{#each g.items as m (m.requirementId)}
						<li class="flex items-start gap-3 py-2">
							<div class="min-w-0 flex-1">
								<a
									href={resolve('/(app)/compliance/requirements/[id]', { id: m.requirementId })}
									class="font-mono text-sm font-semibold text-fg hover:underline"
								>
									{m.ref}
								</a>
								{#if m.title}<span class="ml-1 text-sm text-fg">{m.title}</span>{/if}
								{#if m.statement}<p class="line-clamp-2 text-sm text-fg-muted">
										{m.statement}
									</p>{/if}
							</div>
							{#if data.canManage}
								<form method="POST" action="?/unmapControl" use:enhance={toasted()}>
									<input type="hidden" name="controlId" value={c.id} />
									<input type="hidden" name="requirementId" value={m.requirementId} />
									<Button size="sm" variant="ghost" type="submit" aria-label="Unmap {m.ref}">
										Unmap
									</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
			</section>
		{/each}
	</Card>

	{#if data.canManage}
		<Card
			title="Map to Requirements"
			description="Search the current version of every framework by ref or words."
		>
			<form method="GET" class="flex flex-wrap gap-2">
				<label for="q" class="sr-only">Search requirements</label>
				<Input id="q" name="q" value={data.q} placeholder="e.g. multi-factor, PR.AA, 164.312" />
				<Button type="submit">Search</Button>
			</form>
			{#if data.q}
				{#if data.hits.length === 0}
					<p class="mt-3 text-sm text-fg-muted">No unmapped requirements match “{data.q}”.</p>
				{:else}
					<form
						method="POST"
						action="?/mapControl"
						class="mt-3 flex flex-col gap-2"
						use:enhance={toasted()}
					>
						<input type="hidden" name="controlId" value={c.id} />
						<ul class="divide-y divide-border" aria-label="Matching requirements">
							{#each data.hits as h (h.id)}
								<li class="py-2">
									<label class="flex items-start gap-3">
										<input type="checkbox" name="requirementIds" value={h.id} class="mt-1" />
										<span class="min-w-0 flex-1">
											<span class="font-mono text-sm font-semibold text-fg">{h.ref}</span>
											{#if h.title}<span class="ml-1 text-sm text-fg">{h.title}</span>{/if}
											<span class="ml-1 text-xs text-fg-subtle">{h.frameworkName} {h.version}</span>
											{#if h.statement}<span class="line-clamp-2 block text-sm text-fg-muted">
													{h.statement}
												</span>{/if}
										</span>
									</label>
								</li>
							{/each}
						</ul>
						<div><Button type="submit" variant="primary">Map the Chosen Ones</Button></div>
					</form>
				{/if}
			{/if}
		</Card>
	{/if}
</div>

<Dialog
	bind:open={removing}
	title="Delete {c.ref}?"
	description="Its mappings go too. Controls compliance programs track can't be deleted; make them inactive instead."
>
	<form id="remove-form" method="POST" action="?/remove" use:enhance={toasted()}></form>
	{#snippet footer()}
		<Button onclick={() => (removing = false)}>Cancel</Button>
		<Button type="submit" form="remove-form" variant="danger">Delete It</Button>
	{/snippet}
</Dialog>
