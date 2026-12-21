<!--
	An engine project's Pack tab: make a pack of the project. The project's
	items and everything they need (the plan from the API) are listed by
	kind, the project's own and what they need of this organization's ticked
	to start with. Built-in and missing items, and those of an organization
	above, are shown but can't go in. Download Pack posts to the same export
	as Settings → Packs, which hands the file back.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { untrack } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import { Button, Field, Input } from '@usehuxley/ui';
	import { TriangleAlert } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import type { components } from '@usehuxley/api-client';

	type Plan = components['schemas']['PackPlan'];
	type Item = components['schemas']['PlanItem'];
	type Kind = Item['kind'];
	type Ref = components['schemas']['PlanRef'];

	let {
		project,
		plan,
		orgName,
		canExport,
		pageCount = 0
	}: {
		project: {
			id: string;
			key: string;
			name: string;
			description?: string | null;
			orgId: string;
		};
		/** None when it couldn't be loaded. */
		plan: Plan | null;
		orgName: string | null;
		/** Holds `pack:install`, which exporting needs. */
		canExport: boolean;
		/** How many knowledge pages the project has. */
		pageCount?: number;
	} = $props();

	const KINDS: { kind: Kind; title: string; one: string }[] = [
		{ kind: 'workflows', title: 'Workflows', one: 'workflow' },
		{ kind: 'forms', title: 'Forms', one: 'form' },
		{ kind: 'scripts', title: 'Scripts', one: 'script' },
		{ kind: 'snippets', title: 'Snippets', one: 'snippet' },
		{ kind: 'reports', title: 'Reports', one: 'report' },
		{ kind: 'reportBlocks', title: 'Report blocks', one: 'report block' },
		{ kind: 'widgets', title: 'Widgets', one: 'widget' },
		{ kind: 'dashboards', title: 'Dashboards', one: 'dashboard' },
		{ kind: 'datasets', title: 'Datasets', one: 'dataset' },
		{ kind: 'integrations', title: 'Integrations', one: 'integration' },
		{ kind: 'kbTemplates', title: 'Knowledge templates', one: 'knowledge template' }
	];
	const one = (kind: Kind) => KINDS.find((k) => k.kind === kind)?.one ?? kind;
	const plural = (kind: Kind) => KINDS.find((k) => k.kind === kind)?.title.toLowerCase() ?? kind;
	const refText = (r: Ref) => `${one(r.kind)} ${r.key}`;
	const itemText = (i: Item) => `${one(i.kind)} ${i.name ?? i.key}`;
	const list = (texts: string[]) => texts.join(', ');

	/** A pack owner made from the organization's name: `contoso-ltd`. */
	function ownerOf(name: string | null): string {
		const slug = (name ?? '')
			.toLowerCase()
			.replace(/[^a-z0-9]+/g, '-')
			.replace(/^[^a-z]+|-+$/g, '')
			.slice(0, 64)
			.replace(/-+$/, '');
		return slug || 'my-org';
	}

	let items = $derived(plan?.items ?? []);
	let groups = $derived(
		KINDS.map((k) => ({ ...k, items: items.filter((i) => i.kind === k.kind) })).filter(
			(g) => g.items.length > 0
		)
	);
	/** The ids ticked: what's suggested to start with. */
	const picked = new SvelteSet<string>(
		untrack(() => items.filter((i) => i.exportable && i.suggested && i.id).map((i) => i.id!))
	);
	function toggle(id: string, on: boolean) {
		if (on) picked.add(id);
		else picked.delete(id);
	}

	const keyOf = (i: { kind: Kind; key: string }) => `${i.kind}/${i.key}`;
	let ticked = $derived(new Set(items.filter((i) => i.id && picked.has(i.id)).map(keyOf)));

	// What to tell before downloading.
	let missing = $derived(items.filter((i) => i.status === 'missing'));
	let builtInPacks = $derived([
		...new Set(
			items
				.filter((i) => i.status === 'built_in')
				.map((i) => (i.pack ? `${i.pack.name} (${i.pack.key})` : itemText(i)))
		)
	]);
	let above = $derived(items.filter((i) => i.status === 'parent_org'));
	/** Items that something going in needs, which aren't going in. */
	let leftOut = $derived(
		items.filter(
			(i) =>
				i.exportable &&
				!(i.id && picked.has(i.id)) &&
				i.requiredBy.some((r) => ticked.has(keyOf(r)))
		)
	);
	let variables = $derived(plan?.variables ?? []);
	let hidden = $derived(plan?.hidden ?? []);
	let pickedCount = $derived(picked.size);

	function statusLabel(i: Item): string {
		switch (i.status) {
			case 'project':
				return 'In this project';
			case 'other_project':
				return `In ${i.project?.name ?? 'another project'}`;
			case 'no_project':
				return 'In no project';
			case 'built_in':
				return 'Built in';
			case 'parent_org':
				return 'Organization above';
			case 'missing':
				return 'Missing';
		}
	}
	const statusTone = (i: Item) =>
		i.status === 'missing'
			? 'danger'
			: i.status === 'parent_org'
				? 'warning'
				: i.status === 'project'
					? 'success'
					: i.status === 'other_project'
						? 'info'
						: 'neutral';
</script>

{#if !plan}
	<p class="text-sm text-fg-muted">Could not work out what a pack of this project would hold.</p>
{:else}
	<form
		method="POST"
		action={resolve('/(app)/settings/packs/export')}
		class="flex max-w-4xl flex-col gap-5"
		aria-label="Pack"
	>
		<input type="hidden" name="orgId" value={project.orgId} />
		<section class="rounded-card border border-border bg-surface px-4 py-4">
			<h2 class="text-[15px] font-bold text-fg">Pack Details</h2>
			<p class="mt-0.5 text-[13px] text-fg-muted">
				Workflows go in as their drafts. Connections, secrets and dataset rows never do.
			</p>
			<div class="mt-3 grid gap-3 sm:grid-cols-2">
				<Field label="Pack key" for="pack-key" hint="owner/name, lowercase">
					<Input
						id="pack-key"
						name="key"
						required
						pattern="[a-z][a-z0-9\-]*/[a-z][a-z0-9\-]*"
						value={`${ownerOf(orgName)}/${project.key}`}
					/>
				</Field>
				<Field label="Pack name" for="pack-name">
					<Input id="pack-name" name="name" required maxlength={200} value={project.name} />
				</Field>
				<Field label="Version" for="pack-version" hint="e.g. 1.0.0">
					<Input id="pack-version" name="version" required value="0.1.0" />
				</Field>
				<Field label="Publisher" for="pack-publisher">
					<Input id="pack-publisher" name="publisher" maxlength={200} value={orgName ?? ''} />
				</Field>
				<Field label="Description" for="pack-description" class="sm:col-span-2">
					<Input
						id="pack-description"
						name="description"
						maxlength={2000}
						value={project.description ?? ''}
					/>
				</Field>
			</div>
			<label class="mt-3 flex cursor-pointer items-start gap-2.5">
				<input
					type="checkbox"
					class="mt-0.5 size-4 accent-accent"
					name="projectId"
					value={project.id}
					checked
				/>
				<span>
					<span class="block text-sm font-semibold text-fg">
						Include project and knowledge pages
					</span>
					<span class="block text-[12.5px] text-fg-muted">
						The pack carries the project ({project.key}) and its {pageCount}
						{pageCount === 1 ? 'knowledge page' : 'knowledge pages'}. Installing puts its items in a
						project with this key, made if the organization has none, and adds the pages it doesn't
						have yet.
					</span>
				</span>
			</label>
		</section>

		{#each groups as g (g.kind)}
			<section
				class="rounded-card border border-border bg-surface"
				aria-labelledby="pack-group-{g.kind}"
			>
				<div class="flex items-center gap-2 border-b border-border px-4 py-2.5">
					<h2 id="pack-group-{g.kind}" class="text-[15px] font-bold text-fg">{g.title}</h2>
					<span class="text-[12.5px] text-fg-subtle">{g.items.length}</span>
				</div>
				<ul>
					{#each g.items as item (item.key)}
						{@const label = item.name ?? item.key}
						<li class="border-b border-border px-4 py-2 last:border-b-0">
							<label
								class="flex items-start gap-2.5 {item.exportable
									? 'cursor-pointer'
									: 'cursor-not-allowed'}"
							>
								<input
									type="checkbox"
									class="mt-1 size-4 accent-accent"
									name={item.kind}
									value={item.id ?? ''}
									disabled={!item.exportable || !item.id}
									checked={!!item.id && picked.has(item.id)}
									onchange={(e) => item.id && toggle(item.id, e.currentTarget.checked)}
									aria-label="Include {one(item.kind)} {label}"
								/>
								<span class="min-w-0 flex-1">
									<span class="flex flex-wrap items-center gap-1.5">
										<span
											class="text-sm font-semibold {item.exportable ? 'text-fg' : 'text-fg-muted'}"
										>
											{label}
										</span>
										{#if item.name}
											<span class="font-mono text-xs text-fg-subtle">{item.key}</span>
										{/if}
										<Chip tone={statusTone(item)}>{statusLabel(item)}</Chip>
										{#if item.pack}
											<Chip tone={item.pack.builtIn ? 'neutral' : 'info'}>
												From {item.pack.name}
												{item.pack.version}
											</Chip>
										{/if}
										{#if item.archived}<Chip>Archived</Chip>{/if}
									</span>
									{#if item.requiredBy.length}
										<span class="mt-0.5 block text-[12.5px] text-fg-muted">
											Needed by {list(item.requiredBy.map(refText))}
										</span>
									{/if}
									{#if item.status === 'built_in'}
										<span class="mt-0.5 block text-[12.5px] text-fg-muted">
											Built-in items don't go in packs.{item.pack
												? ` The installer needs the ${item.pack.name} pack.`
												: ''}
										</span>
									{:else if item.status === 'parent_org'}
										<span class="mt-0.5 block text-[12.5px] text-fg-muted">
											It's an organization above's, so it can't go in. The installer needs their
											own.
										</span>
									{:else if item.status === 'missing'}
										<span class="mt-0.5 block text-[12.5px] text-fg-muted">
											Nothing here has this key.
										</span>
									{:else if item.pack && !item.pack.builtIn}
										<span class="mt-0.5 block text-[12.5px] text-fg-muted">
											Installed by the {item.pack.name} pack: the installer can install that pack instead.
										</span>
									{/if}
								</span>
							</label>
						</li>
					{/each}
				</ul>
			</section>
		{:else}
			<p class="text-sm text-fg-subtle">This project has nothing you can see to pack yet.</p>
		{/each}

		{#if missing.length || builtInPacks.length || above.length || leftOut.length || variables.length || hidden.length}
			<section
				class="flex flex-col gap-2 rounded-card border border-warning/40 bg-warning/10 px-4 py-3 text-[13px] text-fg"
				aria-label="Before you download"
			>
				<h2 class="flex items-center gap-2 text-[14px] font-bold">
					<TriangleAlert size={15} class="text-warning" aria-hidden="true" /> Before you download
				</h2>
				<ul class="flex list-disc flex-col gap-1 pl-5">
					{#if missing.length}
						<li>
							<span class="font-semibold">Missing:</span>
							{list(missing.map(itemText))}. Nothing here has
							{missing.length === 1 ? 'that key' : 'those keys'}, so the pack can't bring
							{missing.length === 1 ? 'it' : 'them'}.
						</li>
					{/if}
					{#if builtInPacks.length}
						<li>
							<span class="font-semibold">Needs built-in packs:</span>
							{list(builtInPacks)}.
						</li>
					{/if}
					{#if above.length}
						<li>
							<span class="font-semibold">Needs items of an organization above:</span>
							{list(above.map(itemText))}. The installing organization needs its own.
						</li>
					{/if}
					{#if leftOut.length}
						<li>
							<span class="font-semibold">Needed but not ticked:</span>
							{list(leftOut.map(itemText))}. The installer must have
							{leftOut.length === 1 ? 'it' : 'them'} already.
						</li>
					{/if}
					{#if variables.length}
						<li>
							<span class="font-semibold">Variables the installing organization must set:</span>
							{#each variables as v, n (`${v.namespace}.${v.key}`)}
								<code class="font-mono text-xs">{v.namespace}.{v.key}</code>{n <
								variables.length - 1
									? ', '
									: '.'}
							{/each}
						</li>
					{/if}
					{#each hidden as h (h.kind)}
						<li>
							{h.count}
							{h.count === 1 ? one(h.kind) : plural(h.kind)} it needs
							{h.count === 1 ? "isn't" : "aren't"} shown: you can't view {plural(h.kind)}.
						</li>
					{/each}
				</ul>
			</section>
		{/if}

		<div class="flex flex-wrap items-center gap-3">
			<Button type="submit" variant="primary" disabled={!canExport || pickedCount === 0}>
				Download Pack
			</Button>
			<span class="text-[13px] text-fg-muted">
				{#if !canExport}
					Exporting packs needs the permission to install them (<code class="font-mono text-xs">
						pack:install
					</code>).
				{:else}
					{pickedCount}
					{pickedCount === 1 ? 'item' : 'items'} ticked. The pack isn't signed: sign it with
					<code class="font-mono text-xs">huxley pack sign</code>.
				{/if}
			</span>
		</div>
	</form>
{/if}
