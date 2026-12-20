<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	/**
	 * Ad-hoc scripts on Huxley agent devices (§6.10.3.4): a script that
	 * isn't a library version, approved for one run with a passkey tap.
	 */
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, CodeEditor, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { Zap } from '@lucide/svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const values = $derived(form && 'values' in form ? form.values : null);
	let orgId = $state('');
	let language = $state<'pwsh' | 'python'>('pwsh');
	let chosen = $state<string[]>([]);
	$effect(() => {
		if (values) {
			orgId = values.orgId;
			language = values.language === 'python' ? 'python' : 'pwsh';
			chosen = values.deviceIds;
		}
	});
	// A run goes to one organization's devices.
	const devices = $derived(data.devices.filter((d) => d.orgId === orgId));
	const orgName = (id: string) =>
		data.orgs.find((o) => o.id === id)?.name ?? 'another organization';
	const STATUS_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		awaiting_approval: 'warning',
		dispatched: 'success',
		cancelled: 'neutral',
		expired: 'neutral'
	};
</script>

<PageTitle title="Ad-hoc scripts · Huxley agent · Settings" />

<div class="flex flex-col gap-6">
	<header>
		<p class="text-sm">
			<a class="text-accent hover:underline" href={resolve('/(app)/settings/agents')}>
				Huxley Agent
			</a>
		</p>
		<h2 class="text-xl font-semibold text-fg">Ad-hoc scripts</h2>
		<p class="mt-1 text-sm text-fg-muted">
			A script that isn't in the library, approved for one run. Approvers sign this exact source,
			these parameters and these devices with their passkey; each device checks it all again and
			runs it once. It needs the org root's policy to allow ad-hoc scripts, and devices installed
			with the <code>scripts+adhoc</code> ceiling.
		</p>
	</header>

	<Card title="New run">
		<form method="POST" action="?/create" use:enhance class="grid gap-4 md:grid-cols-2">
			<Field label="Organization" for="adhoc-org">
				<Select
					id="adhoc-org"
					name="orgId"
					required
					bind:value={orgId}
					options={[
						{ value: '', label: 'Choose…' },
						...data.orgs.map((o) => ({ value: o.id, label: o.name }))
					]}
				/>
			</Field>
			<Field label="Title" for="adhoc-title" hint="What it's for, e.g. Restart the print spooler">
				<Input id="adhoc-title" name="title" required maxlength={200} value={values?.title ?? ''} />
			</Field>
			<Field label="Language" for="adhoc-language">
				<Select
					id="adhoc-language"
					name="language"
					bind:value={language}
					options={[
						{ value: 'pwsh', label: 'PowerShell 7' },
						{ value: 'python', label: 'Python 3' }
					]}
				/>
			</Field>
			<div class="md:col-span-2">
				<CodeEditor
					id="adhoc-source"
					name="source"
					label="Script"
					language={language === 'python' ? 'python' : 'powershell'}
					lines={12}
					value={values?.source ?? ''}
				/>
			</div>
			<div class="md:col-span-2">
				<CodeEditor
					id="adhoc-parameters"
					name="parameters"
					label="Parameters (JSON object)"
					language="json"
					lines={4}
					value={values?.parameters ?? '{}'}
				/>
				<p class="mt-1 text-xs text-fg-subtle">
					The script reads them from the JSON file in <code>HUXLEY_PARAMETERS</code>. They're
					approved as they are, and never substituted into the source.
				</p>
			</div>
			<fieldset class="flex max-h-48 flex-col gap-1 overflow-y-auto text-sm md:col-span-2">
				<legend class="mb-1 font-medium text-fg">Devices</legend>
				{#if !orgId}
					<p class="text-fg-muted">Choose an organization first.</p>
				{:else if devices.length === 0}
					<p class="text-fg-muted">
						No active devices of {orgName(orgId)} are installed to allow ad-hoc scripts.
					</p>
				{:else}
					{#each devices as d (d.id)}
						<label class="flex items-center gap-2">
							<input type="checkbox" name="deviceIds" value={d.id} bind:group={chosen} />
							<span class="text-fg">{d.hostname}</span>
							<span class="text-fg-subtle">{d.os}</span>
						</label>
					{/each}
				{/if}
			</fieldset>
			<Field label="Timeout (seconds)" for="adhoc-timeout">
				<Input id="adhoc-timeout" name="timeoutSecs" type="number" min={1} max={3600} value="300" />
			</Field>
			<Field
				label="Approve within (minutes)"
				for="adhoc-expiry"
				hint="At most 24 hours. Devices that are offline until then don't run it."
			>
				<Input
					id="adhoc-expiry"
					name="expiresInMinutes"
					type="number"
					min={1}
					max={1440}
					value="60"
				/>
			</Field>
			{#if form && 'message' in form && form.message}
				<p class="text-sm text-danger md:col-span-2" role="alert">{form.message}</p>
			{/if}
			<div class="md:col-span-2">
				<Button type="submit" disabled={chosen.length === 0}>Ask for Approval</Button>
			</div>
		</form>
	</Card>

	<Card title="Recent runs">
		{#if data.runs.length === 0}
			<EmptyState title="No ad-hoc runs yet" description="Runs you write wait here for approval.">
				{#snippet icon()}<Zap size={20} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Ad-hoc runs">
				{#each data.runs as run (run.id)}
					<li class="flex items-center justify-between gap-4 py-2.5 text-sm">
						<div class="min-w-0">
							<a
								class="font-medium text-fg hover:underline"
								href={resolve('/(app)/settings/agents/adhoc/[id]', { id: run.id })}
							>
								{run.title}
							</a>
							<p class="text-xs text-fg-muted">
								{orgName(run.orgId)} · {run.deviceIds.length}
								{run.deviceIds.length === 1 ? 'device' : 'devices'} · {run.language} ·
								{new Date(run.createdAt).toLocaleString()}
							</p>
						</div>
						<Badge tone={STATUS_TONE[run.status] ?? 'neutral'}>
							{run.status.replace('_', ' ')}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>
