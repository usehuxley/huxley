<!--
	Makes or changes a network discovery profile (ADR-158): what to scan for
	a client, and with which of its own agent devices, in order.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { ArrowDown, ArrowUp } from '@lucide/svelte';
	import { Badge, Button, Dialog, Field, Input, Select, Switch } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { CREATE_MISSING, DEFAULT_METHODS, METHODS } from './scans.ts';

	type Profile = components['schemas']['DiscoveryProfile'];
	type Collector = components['schemas']['DiscoveryCollector'];
	type Option = { value: string; label: string };
	type Credential = { id: string; name: string; orgName: string; version: string };

	let {
		open = $bindable(false),
		profile = null,
		orgs,
		orgId = '',
		done
	}: {
		open?: boolean;
		profile?: Profile | null;
		orgs: Option[];
		orgId?: string;
		done: SubmitFunction;
	} = $props();

	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg';

	// svelte-ignore state_referenced_locally
	let org = $state(profile?.orgId ?? orgId ?? '');
	let sites = $state<Option[]>([]);
	let candidates = $state<Collector[]>([]);
	let credentials = $state<Credential[]>([]);
	// svelte-ignore state_referenced_locally
	let snmpPicked = $state<string[]>(profile?.snmpItems ?? []);
	// svelte-ignore state_referenced_locally
	let picked = $state<string[]>(profile?.collectors ?? []);
	let loading = $state(false);

	$effect(() => {
		const id = org;
		if (!id) {
			sites = [];
			candidates = [];
			credentials = [];
			return;
		}
		loading = true;
		fetch(`${resolve('/(app)/assets/discovery/org')}?org=${encodeURIComponent(id)}`)
			.then((r) => r.json())
			.then((body: { sites: Option[]; collectors: Collector[]; snmp: Credential[] }) => {
				if (org !== id) return;
				sites = body.sites;
				candidates = body.collectors;
				credentials = body.snmp ?? [];
			})
			.catch(() => {
				sites = [];
				candidates = [];
				credentials = [];
			})
			.finally(() => (loading = false));
	});

	const byId = (id: string) => candidates.find((c) => c.deviceId === id);
	let unpicked = $derived(candidates.filter((c) => !picked.includes(c.deviceId)));
	const move = (i: number, by: number) => {
		const next = [...picked];
		const [one] = next.splice(i, 1);
		next.splice(i + by, 0, one);
		picked = next;
	};
	const status = (c: Collector | undefined) =>
		!c
			? { label: 'Not found', tone: 'danger' as const }
			: !c.discovery
				? { label: 'No [discovery] in its config', tone: 'warning' as const }
				: !c.online
					? { label: 'Offline', tone: 'neutral' as const }
					: c.runningScanId
						? { label: 'Scanning', tone: 'info' as const }
						: { label: 'Ready', tone: 'success' as const };
	// svelte-ignore state_referenced_locally
	let methods = $state<string[]>(profile?.methods ?? DEFAULT_METHODS);
	const credential = (id: string) => credentials.find((c) => c.id === id);
	let unpickedCredentials = $derived(credentials.filter((c) => !snmpPicked.includes(c.id)));
	const moveCredential = (i: number, by: number) => {
		const next = [...snmpPicked];
		const [one] = next.splice(i, 1);
		next.splice(i + by, 0, one);
		snmpPicked = next;
	};
</script>

<Dialog
	bind:open
	size="wide"
	title={profile ? `Edit ${profile.name}` : 'New Discovery Profile'}
	description="What to scan for a client, and with which of its own agent devices. A device scans only the networks its own config allows."
>
	<form
		method="POST"
		action="?/saveProfile"
		use:enhance={done}
		class="grid gap-4 sm:grid-cols-2"
		aria-label="Discovery profile"
	>
		<input type="hidden" name="id" value={profile?.id ?? ''} />
		<input type="hidden" name="version" value={profile?.version ?? ''} />
		{#if profile}
			<input type="hidden" name="orgId" value={profile.orgId} />
			<Field label="Client" for="dp-org-fixed">
				<Input id="dp-org-fixed" value={profile.orgName} disabled />
			</Field>
		{:else}
			<Field label="Client" for="dp-org">
				<Select
					id="dp-org"
					name="orgId"
					options={[{ value: '', label: 'Pick a client' }, ...orgs]}
					bind:value={org}
					required
				/>
			</Field>
		{/if}
		<Field label="Site" for="dp-site" hint="Optional">
			<Select
				id="dp-site"
				name="siteId"
				options={[{ value: '', label: 'No site' }, ...sites]}
				value={profile?.siteId ?? ''}
			/>
		</Field>
		<Field label="Name" for="dp-name">
			<Input
				id="dp-name"
				name="name"
				required
				maxlength={100}
				value={profile?.name ?? ''}
				placeholder="Head office"
			/>
		</Field>
		<Field label="New Devices" for="dp-create">
			<Select
				id="dp-create"
				name="createMissing"
				options={CREATE_MISSING}
				value={profile?.createMissing ?? 'review'}
			/>
		</Field>
		<Field label="Ranges" for="dp-ranges" hint="One network a line, e.g. 192.168.10.0/24">
			<textarea id="dp-ranges" name="ranges" rows="3" required class={box}
				>{(profile?.ranges ?? []).join('\n')}</textarea
			>
		</Field>
		<Field label="Exclude" for="dp-exclude" hint="Networks inside them to leave alone">
			<textarea id="dp-exclude" name="exclude" rows="3" class={box}
				>{(profile?.exclude ?? []).join('\n')}</textarea
			>
		</Field>
		<fieldset class="flex flex-col gap-1.5 sm:col-span-2">
			<legend class="mb-1 text-sm font-semibold text-fg">Methods</legend>
			{#each METHODS as m (m.value)}
				<label class="flex items-center gap-2 text-sm text-fg">
					<input
						type="checkbox"
						class="size-4 accent-accent"
						name="methods"
						value={m.value}
						bind:group={methods}
					/>
					{m.label}
				</label>
			{/each}
		</fieldset>
		<Field
			label="TCP Ports"
			for="dp-ports"
			hint="Empty: the usual 14 (remote access, web, files, printing)"
		>
			<Input
				id="dp-ports"
				name="tcpPorts"
				value={(profile?.tcpPorts ?? []).join(', ')}
				placeholder="22, 80, 443, 9100"
			/>
		</Field>
		<label class="flex items-center gap-2 self-end pb-2 text-sm text-fg">
			<input
				type="checkbox"
				class="size-4 accent-accent"
				name="httpHead"
				checked={profile?.httpHead ?? false}
			/>
			Read web page titles
		</label>
		<Field label="Rate" for="dp-rate" hint="Probes a second (1 to 1000)">
			<Input
				id="dp-rate"
				name="ratePps"
				type="number"
				min={1}
				max={1000}
				value={profile?.ratePps ?? 25}
			/>
		</Field>
		<Field label="Longest Run" for="dp-duration" hint="Minutes">
			<Input
				id="dp-duration"
				name="maxDurationMinutes"
				type="number"
				min={1}
				max={1440}
				value={Math.round((profile?.maxDurationSecs ?? 900) / 60)}
			/>
		</Field>
		<Field
			label="Hand On After"
			for="dp-pickup"
			hint="Seconds a collector has to take a scan before the next one gets it"
		>
			<Input
				id="dp-pickup"
				name="pickupSecs"
				type="number"
				min={30}
				max={3600}
				value={profile?.pickupSecs ?? 120}
			/>
		</Field>
		<label class="flex items-center gap-2 self-end pb-2 text-sm text-fg">
			<Switch name="enabled" checked={profile?.enabled ?? true} aria-label="Profile on" />
			On (the nightly scans include it)
		</label>

		<fieldset class="sm:col-span-2">
			<legend class="mb-1 text-sm font-semibold text-fg">Collectors</legend>
			<p class="mb-2 text-xs text-fg-subtle">
				The client's own agent devices, tried in order. A server that's always on, at the site,
				makes the best one.
			</p>
			{#each picked as id (id)}<input type="hidden" name="collectors" value={id} />{/each}
			{#if picked.length}
				<ol
					class="mb-2 flex flex-col divide-y divide-border rounded-card border border-border"
					aria-label="Collectors in order"
				>
					{#each picked as id, i (id)}
						{@const c = byId(id)}
						{@const st = status(c)}
						<li class="flex items-center gap-2 px-3 py-2">
							<span class="w-5 text-xs text-fg-subtle tabular-nums">{i + 1}.</span>
							<span class="flex-1 text-sm text-fg">{c?.hostname ?? (loading ? '…' : id)}</span>
							<Badge tone={st.tone}>{st.label}</Badge>
							<Button
								size="sm"
								variant="ghost"
								aria-label="Move {c?.hostname ?? id} up"
								disabled={i === 0}
								onclick={() => move(i, -1)}
							>
								<ArrowUp size={14} />
							</Button>
							<Button
								size="sm"
								variant="ghost"
								aria-label="Move {c?.hostname ?? id} down"
								disabled={i === picked.length - 1}
								onclick={() => move(i, 1)}
							>
								<ArrowDown size={14} />
							</Button>
							<Button
								size="sm"
								variant="ghost"
								onclick={() => (picked = picked.filter((p) => p !== id))}
							>
								Remove
							</Button>
						</li>
					{/each}
				</ol>
			{/if}
			{#if unpicked.length}
				<ul class="flex flex-col gap-1" aria-label="Devices to add as collectors">
					{#each unpicked as c (c.deviceId)}
						{@const st = status(c)}
						<li class="flex items-center gap-2 text-sm">
							<Button
								size="sm"
								variant="secondary"
								disabled={picked.length >= 8}
								onclick={() => (picked = [...picked, c.deviceId])}
							>
								Add {c.hostname}
							</Button>
							<Badge tone={st.tone}>{st.label}</Badge>
							{#if c.assetType === 'server'}<span class="text-xs text-fg-subtle">Server</span>{/if}
						</li>
					{/each}
				</ul>
			{:else if org && !loading && candidates.length === 0}
				<p class="text-sm text-fg-muted">This client has no agent devices yet.</p>
			{/if}
		</fieldset>

		{#if methods.includes('snmp')}
			<fieldset class="sm:col-span-2">
				<legend class="mb-1 text-sm font-semibold text-fg">SNMP Credentials</legend>
				<p class="mb-2 text-xs text-fg-subtle">
					SNMP items from the client's or your own vault, tried in order on each device (the one
					that answered last time first). Each scan sends them, encrypted, to its collector only.
					Adding one needs permission to reveal it.
				</p>
				{#each snmpPicked as id (id)}<input type="hidden" name="snmpItems" value={id} />{/each}
				{#if snmpPicked.length}
					<ol
						class="mb-2 flex flex-col divide-y divide-border rounded-card border border-border"
						aria-label="SNMP credentials in order"
					>
						{#each snmpPicked as id, i (id)}
							{@const c = credential(id)}
							<li class="flex items-center gap-2 px-3 py-2">
								<span class="w-5 text-xs text-fg-subtle tabular-nums">{i + 1}.</span>
								<span class="flex-1 text-sm text-fg">
									{c?.name ?? (loading ? '…' : 'A vault item you can’t see')}
									{#if c}<span class="text-xs text-fg-subtle">· {c.orgName}</span>{/if}
								</span>
								{#if c}<Badge>{c.version}</Badge>{/if}
								<Button
									size="sm"
									variant="ghost"
									aria-label="Move {c?.name ?? id} up"
									disabled={i === 0}
									onclick={() => moveCredential(i, -1)}
								>
									<ArrowUp size={14} />
								</Button>
								<Button
									size="sm"
									variant="ghost"
									aria-label="Move {c?.name ?? id} down"
									disabled={i === snmpPicked.length - 1}
									onclick={() => moveCredential(i, 1)}
								>
									<ArrowDown size={14} />
								</Button>
								<Button
									size="sm"
									variant="ghost"
									onclick={() => (snmpPicked = snmpPicked.filter((p) => p !== id))}
								>
									Remove
								</Button>
							</li>
						{/each}
					</ol>
				{/if}
				{#if unpickedCredentials.length}
					<ul class="flex flex-wrap gap-2" aria-label="SNMP credentials to add">
						{#each unpickedCredentials as c (c.id)}
							<li>
								<Button
									size="sm"
									variant="secondary"
									disabled={snmpPicked.length >= 4}
									onclick={() => (snmpPicked = [...snmpPicked, c.id])}
								>
									Add {c.name} ({c.version})
								</Button>
							</li>
						{/each}
					</ul>
				{:else if org && !loading && credentials.length === 0}
					<p class="text-sm text-fg-muted">
						No SNMP credentials yet: add one of the SNMP kind on the client's Passwords tab.
					</p>
				{/if}
			</fieldset>
		{/if}

		<div class="flex justify-end gap-2 sm:col-span-2">
			<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save Profile</Button>
		</div>
	</form>
</Dialog>
