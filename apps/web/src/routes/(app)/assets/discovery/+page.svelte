<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { invalidateAll } from '$app/navigation';
	import {
		Building2,
		CircleDot,
		Radar,
		Shapes,
		Clock,
		Plus,
		Network,
		MapPin
	} from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select,
		Tabs,
		toast,
		type BadgeTone
	} from '@usehuxley/ui';
	import SearchField from '#lib/search/SearchField.svelte';
	import ScanList from '#lib/discovery/ScanList.svelte';
	import ProfileEditor from '#lib/discovery/ProfileEditor.svelte';
	import TopologyMap from '#lib/discovery/TopologyMap.svelte';
	import type { TopologyNode } from '#lib/discovery/topology.ts';
	import { scanOpen, scanStatus, METHODS, CREATE_MISSING } from '#lib/discovery/scans.ts';
	import { webLine, webPages } from '#lib/discovery/web.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Device = (typeof data.review)[number];

	// svelte-ignore state_referenced_locally
	let tab = $state(data.tab);
	let tabs = $derived([
		{ value: 'review', label: data.counts.new ? `Review (${data.counts.new})` : 'Review' },
		{ value: 'devices', label: 'Devices' },
		{ value: 'topology', label: 'Topology' },
		{ value: 'scans', label: 'Scans' },
		{ value: 'profiles', label: `Profiles (${data.profiles.length})` }
	]);

	// While a scan is waiting or running, the Scans tab follows it.
	let watching = $derived(tab === 'scans' && data.scans.some(scanOpen));
	$effect(() => {
		if (!watching) return;
		const timer = setInterval(() => void invalidateAll(), 10_000);
		return () => clearInterval(timer);
	});

	type Profile = (typeof data.profiles)[number];
	let editing = $state<Profile | null>(null);
	let editorOpen = $state(false);
	let editorKey = $state(0);
	const edit = (p: Profile | null) => {
		editing = p;
		editorKey += 1;
		editorOpen = true;
	};
	let deleting = $state<Profile | null>(null);
	let deleteOpen = $state(false);
	const methodLabel = (m: string) => METHODS.find((x) => x.value === m)?.label ?? m;
	const modeLabel = (m: string) => CREATE_MISSING.find((x) => x.value === m)?.label ?? m;
	/** Why a profile's client won't be scanned, if it won't. */
	const blocked = (p: Profile) => {
		const s = data.settings[p.orgId];
		if (!s) return null;
		if (!s.clientAllowed) return 'The client switched discovery off';
		if (!s.enabled) return 'Discovery is off for this client';
		return null;
	};

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: true });
			const body =
				result.type === 'success' || result.type === 'failure'
					? (result.data as { message?: string; warn?: boolean } | undefined)
					: undefined;
			toast.push({
				title: body?.message ?? 'Done.',
				tone: result.type !== 'success' ? 'danger' : body?.warn ? 'warning' : 'success'
			});
			if (result.type === 'success') after?.();
		};

	const STATUS: Record<string, { label: string; tone: BadgeTone }> = {
		new: { label: 'Waiting for Review', tone: 'warning' },
		approved: { label: 'Approved', tone: 'success' },
		ignored: { label: 'Ignored', tone: 'neutral' },
		managed: { label: 'Has an Agent', tone: 'info' }
	};
	const STATUS_OPTIONS = Object.entries(STATUS).map(([value, s]) => ({ value, label: s.label }));
	const typeName = (d: Device) =>
		d.suggestedTypeName ?? data.types.find((t) => t.value === d.suggestedType)?.label ?? 'Unknown';
	const sure = (c: number): BadgeTone => (c >= 80 ? 'success' : c >= 40 ? 'info' : 'neutral');
	const mac = (d: Device) => d.primaryMac ?? d.macs.find((m) => m.universal)?.mac ?? '';
	const seen = (at: string) => new Date(at).toLocaleString();
	const one = (value: string) => (value ? [value] : []);
	const pickOne = (key: string) => (selected: string[]) =>
		refilter({ [key]: selected[0], tab: 'devices' });
	let showOrg = $derived(data.orgs.length > 1);

	// Picked for a bulk decision (in the review queue).
	let picked = $state<string[]>([]);
	let allPicked = $derived(data.review.length > 0 && picked.length === data.review.length);
	$effect(() => {
		const ids = new Set(data.review.map((d) => d.id));
		if (picked.some((p) => !ids.has(p))) picked = picked.filter((p) => ids.has(p));
	});

	// Chosen asset type per device before approving (default: suggested).
	let chosen = $state<Record<string, string>>({});

	let merging = $state<Device | null>(null);
	let mergeOpen = $state(false);
	let ignoring = $state<Device | null>(null);
	let ignoreOpen = $state(false);
	let bulkIgnoreOpen = $state(false);

	// Devices tab search (in the address).
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status || data.type || data.missing));

	const TH =
		'border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle';
</script>

<PageTitle title="Discovery · Assets" />

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<p class="text-sm">
				<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/assets')}>Assets</a>
			</p>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Discovery</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Devices found on your clients' networks. Approve them as assets, merge them into assets you
				have, or ignore them. Profiles say what to scan, and with which agent devices.
			</p>
		</div>
		{#if showOrg}
			<div class="ml-auto">
				<FilterMenu
					label="Organization"
					icon={Building2}
					single
					options={data.orgs}
					selected={one(data.orgId)}
					onchange={(s: string[]) => refilter({ org: s[0], tab, site: undefined })}
				/>
			</div>
		{/if}
	</div>

	<Tabs bind:value={tab} items={tabs} label="Discovery sections">
		{#snippet panel(value)}
			{#if value === 'review'}
				{#if data.review.length === 0}
					<EmptyState
						title="Nothing to review"
						description="When a network scan finds devices that aren't assets yet, they wait here."
					>
						{#snippet icon()}<Radar size={20} />{/snippet}
					</EmptyState>
				{:else}
					{#if data.canReview}
						<div class="mb-2.5 flex flex-wrap items-center gap-2" aria-label="Bulk decisions">
							<label class="flex items-center gap-2 text-sm text-fg-muted">
								<input
									type="checkbox"
									class="size-4 accent-accent"
									aria-label="Pick all devices waiting for review"
									checked={allPicked}
									onchange={(e) =>
										(picked = e.currentTarget.checked ? data.review.map((d) => d.id) : [])}
								/>
								{picked.length ? `${picked.length} picked` : 'Pick all'}
							</label>
							<form method="POST" action="?/bulk" use:enhance={done(() => (picked = []))}>
								<input type="hidden" name="action" value="approve" />
								{#each picked as id (id)}<input type="hidden" name="ids" value={id} />{/each}
								<Button type="submit" size="sm" disabled={picked.length === 0}>
									Approve Picked
								</Button>
							</form>
							<Button
								size="sm"
								variant="ghost"
								disabled={picked.length === 0}
								onclick={() => (bulkIgnoreOpen = true)}
							>
								Ignore Picked
							</Button>
						</div>
					{/if}
					<ul class="flex flex-col gap-2" aria-label="Devices waiting for review">
						{#each data.review as d (d.id)}
							<li
								class="rounded-card border border-border bg-surface p-3"
								aria-label={d.displayName}
							>
								<div class="flex flex-wrap items-start gap-3">
									{#if data.canReview}
										<input
											type="checkbox"
											class="mt-1 size-4 accent-accent"
											aria-label="Pick {d.displayName}"
											checked={picked.includes(d.id)}
											onchange={(e) =>
												(picked = e.currentTarget.checked
													? [...picked, d.id]
													: picked.filter((p) => p !== d.id))}
										/>
									{/if}
									<div class="min-w-0 flex-1">
										<p class="font-bold text-fg">{d.displayName}</p>
										<p class="text-[13px] text-fg-muted">
											{[d.vendor, d.model].filter(Boolean).join(' · ')}
										</p>
										<p class="mt-1 font-mono text-xs text-fg-subtle">
											{d.ips.join(', ')}{mac(d) ? ` · ${mac(d)}` : ''}
										</p>
										{#if webPages(d.services).length}
											<ul class="mt-1 text-xs break-words text-fg-subtle" aria-label="Web pages">
												{#each webPages(d.services) as w, i (i)}
													<li>Web {webLine(w)}</li>
												{/each}
											</ul>
										{/if}
										<p class="mt-1 text-xs text-fg-subtle">
											{#if showOrg}{d.orgName}{d.siteName ? ` · ${d.siteName}` : ''} ·
											{/if}First seen {seen(d.firstSeen)}
										</p>
										{#if d.possibleAssetId}
											<p class="mt-1 text-[13px] text-warning">
												Might be
												<a
													class="font-semibold hover:underline"
													href={resolve('/(app)/assets/[id]', { id: d.possibleAssetId })}
												>
													{d.possibleAssetName}
												</a>
												(same name)
											</p>
										{/if}
									</div>
									<div class="flex flex-col items-end gap-1">
										<span class="flex items-center gap-1.5 text-[13px] text-fg">
											{typeName(d)}
											<Badge tone={sure(d.confidence)}>{d.confidence}%</Badge>
										</span>
										{#if d.evidence.length}
											<details class="text-right text-xs text-fg-muted">
												<summary class="cursor-pointer select-none">Why?</summary>
												<ul class="mt-1 flex flex-col gap-0.5" aria-label="Evidence">
													{#each d.evidence as e, i (i)}
														<li>{e.detail}</li>
													{/each}
												</ul>
											</details>
										{/if}
									</div>
								</div>
								{#if data.canReview}
									<div class="mt-3 flex flex-wrap items-end gap-2 border-t border-border pt-3">
										<form
											method="POST"
											action="?/approve"
											use:enhance={done()}
											class="flex items-end gap-2"
										>
											<input type="hidden" name="id" value={d.id} />
											<input type="hidden" name="version" value={d.version} />
											<div class="w-48">
												<Select
													name="typeKey"
													aria-label="Asset type for {d.displayName}"
													options={data.types}
													value={chosen[d.id] ?? d.suggestedType}
													onchange={(e: Event) =>
														(chosen[d.id] = (e.currentTarget as HTMLSelectElement).value)}
												/>
											</div>
											<Button type="submit" size="sm" variant="primary">Approve</Button>
										</form>
										<Button
											size="sm"
											variant="secondary"
											onclick={() => {
												merging = d;
												mergeOpen = true;
											}}
										>
											Merge Into Asset
										</Button>
										<Button
											size="sm"
											variant="ghost"
											onclick={() => {
												ignoring = d;
												ignoreOpen = true;
											}}
										>
											Ignore
										</Button>
									</div>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
			{:else if value === 'devices'}
				<div class="mb-2.5 flex flex-wrap items-center gap-2" role="search">
					<SearchBox
						label="Search devices"
						placeholder="Name, IP, MAC, vendor, model"
						class="w-72"
						bind:value={query}
						oninput={searchSoon}
						onsubmit={(q: string) => refilter({ q, tab: 'devices' })}
					/>
					<FilterMenu
						label="Status"
						icon={CircleDot}
						single
						options={STATUS_OPTIONS}
						selected={one(data.status)}
						onchange={pickOne('status')}
					/>
					<FilterMenu
						label="Type"
						icon={Shapes}
						single
						options={data.types}
						selected={one(data.type)}
						onchange={pickOne('type')}
					/>
					<FilterMenu
						label="Seen"
						icon={Clock}
						single
						options={[{ value: '1', label: 'Not Seen Lately' }]}
						selected={data.missing ? ['1'] : []}
						onchange={pickOne('missing')}
					/>
					{#if filtering}
						<button
							type="button"
							class="text-[13px] font-semibold text-accent hover:underline"
							onclick={() => {
								query = '';
								refilter({
									q: undefined,
									status: undefined,
									type: undefined,
									missing: undefined,
									tab: 'devices'
								});
							}}
						>
							Clear Filters
						</button>
					{/if}
				</div>
				{#if data.devices.length === 0}
					<EmptyState
						title={filtering ? 'No devices match' : 'No devices found yet'}
						description={filtering
							? 'Try another search, or clear the filters.'
							: 'Devices show here once a network scan or an import finds them.'}
					>
						{#snippet icon()}<Radar size={20} />{/snippet}
					</EmptyState>
				{:else}
					<div class="overflow-x-auto rounded-card border border-border bg-surface">
						<table class="w-full border-collapse text-sm" aria-label="Discovered devices">
							<thead>
								<tr>
									<th class={TH}>Name</th>
									<th class={TH}>IP Address</th>
									<th class="{TH} hidden md:table-cell">MAC Address</th>
									<th class="{TH} hidden lg:table-cell">Vendor</th>
									<th class={TH}>Type</th>
									{#if showOrg}<th class="{TH} hidden md:table-cell">Client</th>{/if}
									<th class={TH}>Status</th>
									<th class="{TH} hidden lg:table-cell">Last Seen</th>
									<th class={TH}><span class="sr-only">Actions</span></th>
								</tr>
							</thead>
							<tbody>
								{#each data.devices as d (d.id)}
									<tr class="border-b border-border last:border-b-0 hover:bg-surface-sunken">
										<td class="h-12 px-2.5">
											{#if d.assetId}
												<a
													class="font-bold text-fg hover:underline"
													href={resolve('/(app)/assets/[id]', { id: d.assetId })}
												>
													{d.displayName}
												</a>
											{:else}
												<span class="font-bold text-fg">{d.displayName}</span>
											{/if}
											{#if d.missingSince}
												<span class="ml-1 text-xs text-warning">Not seen lately</span>
											{/if}
										</td>
										<td class="px-2.5 font-mono text-xs text-fg-muted">{d.ips[0] ?? ''}</td>
										<td class="hidden px-2.5 font-mono text-xs text-fg-muted md:table-cell">
											{mac(d)}
										</td>
										<td class="hidden px-2.5 text-[13px] text-fg-muted lg:table-cell">
											{d.vendor ?? ''}
										</td>
										<td class="px-2.5 text-[13px] text-fg-muted">{typeName(d)}</td>
										{#if showOrg}
											<td class="hidden px-2.5 text-[13px] text-fg-muted md:table-cell">
												{d.orgName}
											</td>
										{/if}
										<td class="px-2.5 whitespace-nowrap">
											<Badge tone={STATUS[d.status]?.tone ?? 'neutral'}>
												{STATUS[d.status]?.label ?? d.status}
											</Badge>
										</td>
										<td class="hidden px-2.5 text-[13px] text-fg-muted lg:table-cell">
											{seen(d.lastSeen)}
										</td>
										<td class="px-2.5 text-right">
											{#if data.canReview && d.status === 'ignored'}
												<form method="POST" action="?/restore" use:enhance={done()}>
													<input type="hidden" name="id" value={d.id} />
													<Button
														type="submit"
														size="sm"
														variant="ghost"
														aria-label="Restore {d.displayName}"
													>
														Restore
													</Button>
												</form>
											{/if}
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
			{:else if value === 'topology'}
				{#if !data.mapOrg}
					<EmptyState
						title="Choose a Client"
						description="The map shows one client's network. Pick one with Organization above."
					>
						{#snippet icon()}<Network size={20} />{/snippet}
					</EmptyState>
				{:else if !data.topology}
					<EmptyState title="No Map" description="You can't see this client's discovered devices.">
						{#snippet icon()}<Network size={20} />{/snippet}
					</EmptyState>
				{:else}
					{#if data.topology.sites.length > 1}
						<div class="mb-2.5 flex justify-end">
							<FilterMenu
								label="Site"
								icon={MapPin}
								single
								options={data.topology.sites.map((s) => ({ value: s.id, label: s.name }))}
								selected={one(data.siteId)}
								onchange={(s: string[]) => refilter({ site: s[0], tab: 'topology' })}
							/>
						</div>
					{/if}
					<TopologyMap
						topology={data.topology}
						ondevice={(n: TopologyNode) => {
							tab = 'devices';
							query = n.ip ?? n.mac ?? n.name;
							refilter({
								q: query,
								tab: 'devices',
								status: undefined,
								type: undefined,
								missing: undefined
							});
						}}
					/>
					{#if data.topology.blocked.length > 0}
						<section class="mt-4" aria-label="Removed From the CMDB">
							<h3 class="mb-0.5 text-sm font-bold text-fg">
								Removed From the CMDB ({data.topology.blocked.length})
							</h3>
							<p class="mb-1.5 text-xs text-fg-subtle">
								Someone deleted these relationships, so scans don't add them back.
							</p>
							<ul class="divide-y divide-border rounded-control border border-border text-[13px]">
								{#each data.topology.blocked as b (b.id)}
									<li class="flex items-center justify-between gap-3 px-2.5 py-1.5">
										<span class="text-fg">
											{b.aName} ↔ {b.bName}
											<span class="text-xs text-fg-subtle">
												· removed {seen(b.createdAt)}{b.createdByName
													? ` by ${b.createdByName}`
													: ''}
											</span>
										</span>
										{#if data.canWriteAssets}
											<form method="POST" action="?/allowRelationship" use:enhance={done()}>
												<input type="hidden" name="id" value={b.id} />
												<input type="hidden" name="name" value="{b.aName} and {b.bName}" />
												<Button
													type="submit"
													size="sm"
													variant="ghost"
													aria-label="Allow {b.aName} and {b.bName} Again"
												>
													Allow Again
												</Button>
											</form>
										{/if}
									</li>
								{/each}
							</ul>
						</section>
					{/if}
				{/if}
			{:else if value === 'scans'}
				{#if data.scans.length === 0}
					<EmptyState
						title="No scans yet"
						description="Scans show here once a profile is scanned, by hand or on its nightly schedule."
					>
						{#snippet icon()}<Radar size={20} />{/snippet}
					</EmptyState>
				{:else}
					{#if watching}
						<p class="mb-2 text-xs text-fg-subtle" aria-live="polite">
							Following the scans in progress.
						</p>
					{/if}
					<ScanList scans={data.scans} {showOrg} />
				{/if}
			{:else if value === 'profiles'}
				{#if data.canManage}
					<div class="mb-2.5 flex justify-end">
						<Button variant="primary" onclick={() => edit(null)}>
							<Plus size={16} /> New Profile
						</Button>
					</div>
				{/if}
				{#if data.profiles.length === 0}
					<EmptyState
						title="No profiles yet"
						description="A profile says which networks to scan for a client, and which of its agent devices scan them."
					>
						{#snippet icon()}<Radar size={20} />{/snippet}
					</EmptyState>
				{:else}
					<ul class="flex flex-col gap-2" aria-label="Discovery profiles">
						{#each data.profiles as p (p.id)}
							{@const why = blocked(p)}
							<li class="rounded-card border border-border bg-surface p-3" aria-label={p.name}>
								<div class="flex flex-wrap items-start gap-3">
									<div class="min-w-0 flex-1">
										<p class="flex flex-wrap items-center gap-2 font-bold text-fg">
											{p.name}
											{#if !p.enabled}<Badge tone="neutral">Off</Badge>{/if}
											{#if why}<Badge tone="warning">{why}</Badge>{/if}
											{#if p.collectors.length === 0}<Badge tone="warning">No Collector</Badge>{/if}
										</p>
										<p class="text-[13px] text-fg-muted">
											{p.orgName}{p.siteName ? ` · ${p.siteName}` : ''}
										</p>
										<p class="mt-1 font-mono text-xs text-fg-subtle">
											{p.ranges.join(', ')}{p.exclude.length
												? ` · not ${p.exclude.join(', ')}`
												: ''}
										</p>
										<p class="mt-1 text-xs text-fg-subtle">
											{p.methods.map(methodLabel).join(', ')} · {p.ratePps} a second ·
											{p.collectors.length}
											{p.collectors.length === 1 ? 'collector' : 'collectors'} · New devices: {modeLabel(
												p.createMissing
											)}
										</p>
										{#if p.lastScan}
											{@const st = scanStatus(p.lastScan)}
											<p class="mt-1 flex items-center gap-1.5 text-xs text-fg-subtle">
												Last scan {new Date(p.lastScan.createdAt).toLocaleString()}
												<Badge tone={st.tone}>{st.label}</Badge>
												{p.lastScan.hosts}
												{p.lastScan.hosts === 1 ? 'host' : 'hosts'}
											</p>
										{/if}
									</div>
									{#if data.canManage}
										<div class="flex flex-wrap items-center gap-2">
											<form method="POST" action="?/scanProfile" use:enhance={done()}>
												<input type="hidden" name="id" value={p.id} />
												<Button
													type="submit"
													size="sm"
													variant="primary"
													disabled={!p.enabled || p.collectors.length === 0 || Boolean(why)}
													aria-label="Scan {p.name} now"
												>
													Scan Now
												</Button>
											</form>
											<Button size="sm" variant="secondary" onclick={() => edit(p)}>Edit</Button>
											<Button
												size="sm"
												variant="ghost"
												onclick={() => {
													deleting = p;
													deleteOpen = true;
												}}
											>
												Delete
											</Button>
										</div>
									{/if}
								</div>
							</li>
						{/each}
					</ul>
				{/if}
			{/if}
		{/snippet}
	</Tabs>
</div>

<Dialog
	bind:open={mergeOpen}
	title={merging ? `Merge ${merging.displayName}` : 'Merge'}
	description="Keep it as an asset you have. Values someone set by hand on the asset stay."
>
	{#if merging}
		<form
			method="POST"
			action="?/approve"
			use:enhance={done(() => (mergeOpen = false))}
			class="flex flex-col gap-4"
		>
			<input type="hidden" name="id" value={merging.id} />
			<input type="hidden" name="version" value={merging.version} />
			<SearchField
				id="merge-into"
				name="mergeInto"
				source="/assets/find"
				params={{ org: merging.orgId }}
				label="Asset"
				placeholder="Find an asset of {merging.orgName}"
				autofocus
			/>
			<div class="flex justify-end gap-2">
				<Button variant="ghost" onclick={() => (mergeOpen = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Merge</Button>
			</div>
		</form>
	{/if}
</Dialog>

<Dialog
	bind:open={ignoreOpen}
	title={ignoring ? `Ignore ${ignoring.displayName}` : 'Ignore'}
	description="It leaves the review queue, and scans stop updating it. You can restore it from Devices."
>
	{#if ignoring}
		<form
			method="POST"
			action="?/ignore"
			use:enhance={done(() => (ignoreOpen = false))}
			class="flex flex-col gap-4"
		>
			<input type="hidden" name="id" value={ignoring.id} />
			<input type="hidden" name="version" value={ignoring.version} />
			<Field label="Reason" for="ignore-reason" hint="Optional, e.g. Guest phone">
				<Input id="ignore-reason" name="reason" maxlength={500} />
			</Field>
			<div class="flex justify-end gap-2">
				<Button variant="ghost" onclick={() => (ignoreOpen = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Ignore</Button>
			</div>
		</form>
	{/if}
</Dialog>

{#key editorKey}
	<ProfileEditor
		bind:open={editorOpen}
		profile={editing}
		orgs={data.orgs}
		orgId={data.orgId}
		done={done(() => (editorOpen = false))}
	/>
{/key}

<Dialog
	bind:open={deleteOpen}
	title={deleting ? `Delete ${deleting.name}` : 'Delete'}
	description="Its scans and the devices they found are kept."
>
	{#if deleting}
		<form
			method="POST"
			action="?/deleteProfile"
			use:enhance={done(() => (deleteOpen = false))}
			class="flex justify-end gap-2"
		>
			<input type="hidden" name="id" value={deleting.id} />
			<Button variant="ghost" onclick={() => (deleteOpen = false)}>Cancel</Button>
			<Button type="submit" variant="danger">Delete</Button>
		</form>
	{/if}
</Dialog>

<Dialog
	bind:open={bulkIgnoreOpen}
	title="Ignore {picked.length} {picked.length === 1 ? 'Device' : 'Devices'}"
	description="They leave the review queue, and scans stop updating them."
>
	<form
		method="POST"
		action="?/bulk"
		use:enhance={done(() => {
			bulkIgnoreOpen = false;
			picked = [];
		})}
		class="flex flex-col gap-4"
	>
		<input type="hidden" name="action" value="ignore" />
		{#each picked as id (id)}<input type="hidden" name="ids" value={id} />{/each}
		<Field label="Reason" for="bulk-reason" hint="Optional">
			<Input id="bulk-reason" name="reason" maxlength={500} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (bulkIgnoreOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Ignore</Button>
		</div>
	</form>
</Dialog>
