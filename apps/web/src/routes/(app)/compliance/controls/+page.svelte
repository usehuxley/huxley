<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);
	let q = $state('');
	let shown = $derived(
		data.controls.filter((c) =>
			`${c.ref} ${c.name} ${c.category ?? ''}`.toLowerCase().includes(q.trim().toLowerCase())
		)
	);
</script>

<svelte:head>
	<title>Controls · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Controls</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				What you do to meet requirements. Map a control once and it counts in every framework it
				meets.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Add a control
				</Button>
			</div>
		{/if}
	</div>

	{#if data.controls.length === 0}
		<EmptyState
			title="No controls yet"
			description="Add the controls you implement, such as MFA for every user or immutable backups, then map them to framework requirements."
		/>
	{:else}
		<div class="max-w-sm">
			<label for="filter" class="sr-only">Filter controls</label>
			<Input id="filter" bind:value={q} placeholder="Filter controls" />
		</div>
		<Card>
			<ul class="divide-y divide-border" aria-label="Controls">
				{#each shown as c (c.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/compliance/controls/[id]', { id: c.id })}
								class="text-sm text-fg hover:underline"
							>
								<span class="font-mono font-semibold">{c.ref}</span>
								{c.name}
							</a>
							{#if c.category}<span class="ml-2 text-xs text-fg-subtle">{c.category}</span>{/if}
							{#if !c.active}<Badge>Inactive</Badge>{/if}
						</div>
						<div class="flex flex-wrap gap-1.5">
							{#each c.frameworks as f (f.frameworkId)}
								<Badge tone="info">{f.name} · {f.count}</Badge>
							{:else}
								<span class="text-xs text-fg-subtle">Not mapped</span>
							{/each}
						</div>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={adding} title="Add a control">
	<form
		id="control-form"
		method="POST"
		action="?/create"
		class="grid gap-3 sm:grid-cols-3"
		use:enhance={toasted()}
	>
		<Field label="Ref" for="control-ref" hint="e.g. IAM-01">
			<Input id="control-ref" name="ref" required maxlength={40} />
		</Field>
		<Field label="Name" for="control-name" class="sm:col-span-2">
			<Input id="control-name" name="name" required maxlength={200} />
		</Field>
		<Field label="Category" for="control-category" class="sm:col-span-3">
			<Input id="control-category" name="category" maxlength={100} placeholder="Identity" />
		</Field>
		<Field label="Description" for="control-description" class="sm:col-span-3">
			<textarea
				id="control-description"
				name="description"
				rows="4"
				maxlength={10000}
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="control-form" variant="primary">Add it</Button>
	{/snippet}
</Dialog>
