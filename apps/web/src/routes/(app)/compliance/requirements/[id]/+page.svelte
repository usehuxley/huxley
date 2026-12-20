<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Card, Field, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let r = $derived(data.requirement);
	let controlId = $state('');
	$effect(() => {
		if (!data.controls.some((c) => c.id === controlId)) controlId = data.controls[0]?.id ?? '';
	});
</script>

<PageTitle title={`${r.ref} · ${r.frameworkName}`} />

<div class="flex flex-col gap-5">
	<div>
		<a
			href={resolve('/(app)/compliance/frameworks/[id]', { id: r.frameworkId })}
			class="text-sm text-fg-muted hover:text-fg"
		>
			{r.frameworkName}
			{r.version}
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
			<span class="font-mono">{r.ref}</span>
			{#if r.title}{r.title}{/if}
		</h1>
		{#if r.kind}<p class="mt-1 text-sm text-fg-subtle">{r.kind}</p>{/if}
	</div>

	{#if r.statement}
		<Card title="Requirement">
			<p class="text-sm whitespace-pre-line text-fg">{r.statement}</p>
		</Card>
	{/if}
	{#if r.guidance}
		<Card title="Guidance">
			<p class="text-sm whitespace-pre-line text-fg-muted">{r.guidance}</p>
		</Card>
	{/if}

	<Card title="Controls" description="The controls that meet this requirement.">
		{#if r.controls.length === 0}
			<p class="text-sm text-fg-muted">No control maps to this requirement yet.</p>
		{:else}
			<ul class="divide-y divide-border" aria-label="Mapped controls">
				{#each r.controls as c (c.id)}
					<li class="flex items-center gap-3 py-2">
						<a
							href={resolve('/(app)/compliance/controls/[id]', { id: c.id })}
							class="flex-1 text-sm text-fg hover:underline"
						>
							<span class="font-mono font-semibold">{c.ref}</span>
							{c.name}
						</a>
						{#if data.canManage}
							<form method="POST" action="?/unmapControl" use:enhance={toasted()}>
								<input type="hidden" name="controlId" value={c.id} />
								<input type="hidden" name="requirementId" value={r.id} />
								<Button size="sm" variant="ghost" type="submit" aria-label="Unmap {c.ref}">
									Unmap
								</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if data.canManage && r.assessable && data.controls.length > 0}
			<form
				method="POST"
				action="?/mapControl"
				class="mt-4 flex flex-wrap items-end gap-2"
				use:enhance={toasted()}
			>
				<input type="hidden" name="requirementIds" value={r.id} />
				<Field label="Map a control" for="add-control">
					<Select
						id="add-control"
						name="controlId"
						bind:value={controlId}
						options={data.controls.map((c) => ({ value: c.id, label: `${c.ref} · ${c.name}` }))}
					/>
				</Field>
				<Button type="submit">Map</Button>
			</form>
		{/if}
	</Card>
</div>
