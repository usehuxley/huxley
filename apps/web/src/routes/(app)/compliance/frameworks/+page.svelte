<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Upload } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let importing = $state(false);
	let installing = $state('');

	const pct = (n: number, of: number) => (of > 0 ? Math.round((n / of) * 100) : 0);
	let available = $derived(data.builtin.filter((b) => !b.installed));
</script>

<PageTitle title="Frameworks" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Frameworks</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				The standards and regulations you track compliance against, and how much of each your
				controls cover.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (importing = true)}>
					<Upload size={16} /> Import a Framework
				</Button>
			</div>
		{/if}
	</div>

	{#if data.frameworks.length === 0}
		<EmptyState
			title="No frameworks yet"
			description="Install one of the built-in frameworks below, or import your own (OSCAL, JSON or CSV)."
		/>
	{:else}
		<Card title="Installed">
			<ul class="divide-y divide-border" aria-label="Installed frameworks">
				{#each data.frameworks as f (f.id)}
					{@const v = f.versions.find((x) => x.current) ?? f.versions[0]}
					<li class="flex flex-wrap items-center gap-3 py-3">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/compliance/frameworks/[id]', { id: f.id })}
								class="font-semibold text-fg hover:underline"
							>
								{f.name}
							</a>
							<span class="ml-1 text-sm text-fg-muted">{v?.version}</span>
							{#if f.publisher}<p class="text-xs text-fg-subtle">{f.publisher}</p>{/if}
						</div>
						{#if v}
							<div class="w-48 text-right text-sm text-fg-muted">
								<span title="Requirements at least one control maps to">
									{v.mappedCount} of {v.assessableCount} mapped
								</span>
								<div
									class="mt-1 h-1.5 overflow-hidden rounded-full bg-surface-sunken"
									role="presentation"
								>
									<div
										class="h-full rounded-full bg-accent"
										style="width: {pct(v.mappedCount, v.assessableCount)}%"
									></div>
								</div>
							</div>
						{/if}
						{#if f.versions.length > 1}<Badge>{f.versions.length} versions</Badge>{/if}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}

	{#if available.length > 0}
		<Card
			title="Built In"
			description="Frameworks whose text may be shared freely ship with Huxley. For copyrighted ones (ISO 27001, SOC 2, PCI DSS, CIS Controls), import your licensed copy."
		>
			<ul class="grid gap-3 md:grid-cols-2" aria-label="Built-in frameworks">
				{#each available as b (b.key)}
					<li class="flex flex-col gap-2 rounded-lg border border-border p-4">
						<div>
							<p class="font-semibold text-fg">
								{b.name} <span class="font-normal text-fg-muted">{b.version}</span>
							</p>
							<p class="text-xs text-fg-subtle">{b.publisher}</p>
						</div>
						<p class="text-sm text-fg-muted">{b.description}</p>
						{#if data.canManage}
							<form
								method="POST"
								action="?/install"
								class="mt-auto"
								use:enhance={toasted(undefined, (on) => (installing = on ? b.key : ''))}
							>
								<input type="hidden" name="key" value={b.key} />
								<Button type="submit" disabled={installing !== ''}>
									{installing === b.key ? 'Installing…' : `Install ${b.name}`}
								</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog
	bind:open={importing}
	title="Import a Framework"
	description="An OSCAL catalog (JSON), a Huxley framework file, or a CSV with ref, title, statement, parent and assessable columns."
>
	<form
		id="import-form"
		method="POST"
		action="?/import"
		enctype="multipart/form-data"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted((d) => {
			importing = false;
			if (typeof d.frameworkId === 'string')
				void goto(resolve('/(app)/compliance/frameworks/[id]', { id: d.frameworkId }));
		})}
	>
		<div class="sm:col-span-2">
			<Field label="File" for="import-file">
				<input
					id="import-file"
					name="file"
					type="file"
					required
					accept=".json,.csv,application/json,text/csv"
					class="text-sm text-fg"
				/>
			</Field>
		</div>
		<Field label="Key" for="import-key" hint="Lower-case, e.g. iso-27001. Needed for CSV.">
			<Input id="import-key" name="key" maxlength={64} />
		</Field>
		<Field label="Version" for="import-version" hint="Needed for CSV.">
			<Input id="import-version" name="version" maxlength={40} />
		</Field>
		<div class="sm:col-span-2">
			<Field label="Name" for="import-name" hint="Needed for CSV.">
				<Input id="import-name" name="name" maxlength={200} />
			</Field>
		</div>
		<Field label="Publisher" for="import-publisher">
			<Input id="import-publisher" name="publisher" maxlength={200} />
		</Field>
		<Field label="Licence" for="import-licence" hint="Under what terms you may use the text.">
			<Input id="import-licence" name="licence" maxlength={1000} />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (importing = false)}>Cancel</Button>
		<Button type="submit" form="import-form" variant="primary">Import</Button>
	{/snippet}
</Dialog>
