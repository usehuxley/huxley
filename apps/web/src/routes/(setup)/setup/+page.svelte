<script lang="ts">
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { onMount } from 'svelte';
	import { invalidateAll } from '$app/navigation';
	import { Badge, Button, Field, HuxleyMark, Input, Switch } from '@usehuxley/ui';
	import { createPasskey, isCancelled, passkeysSupported, postJson } from '#lib/passkey.ts';
	import EmailSettingsForm from '#lib/email/EmailSettingsForm.svelte';
	import type { EmailFormResult } from '#lib/email/form.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let busy = $state(false);

	const LABELS: Record<string, string> = {
		passkey: 'Passkey',
		account: 'Your account',
		start: 'Start',
		company: 'Company',
		email: 'Email',
		modules: 'Modules',
		packs: 'Built-in packs',
		registry: 'From a registry'
	};

	const pending: SubmitFunction = () => {
		busy = true;
		return async ({ update }) => {
			await update({ reset: false });
			busy = false;
		};
	};

	let errors = $derived(
		form && 'errors' in form
			? (form.errors as Record<string, string>)
			: ({} as Record<string, string>)
	);
	let message = $derived(form && 'message' in form ? String(form.message) : null);
	let emailResult = $derived(form && 'email' in form ? (form.email as EmailFormResult) : undefined);
	let failed = $derived(form && 'failed' in form ? (form.failed as string[]) : []);
	let at = $derived(data.step === 'finish' ? data.steps.length : data.steps.indexOf(data.step));

	/** Restore From Backup (sc-328): what was typed, kept after an error. */
	let restoreValues = $derived(
		form && 'restoreValues' in form ? (form.restoreValues as Record<string, string>) : {}
	);
	const restoreValue = (key: string) => restoreValues[key] ?? '';
	// svelte-ignore state_referenced_locally
	let restoreProvider = $state(
		form && 'restoreValues' in form
			? String((form.restoreValues as Record<string, string>).provider || 's3')
			: 's3'
	);
	/** After a restore every Huxley process restarts (sc-428): wait for it. */
	let restarting = $state(false);
	let restartSlow = $state(false);
	async function restoreStatus(): Promise<string> {
		try {
			const res = await fetch('/setup/restore-state');
			return String(((await res.json()) as { status?: string }).status ?? 'unreachable');
		} catch {
			return 'unreachable';
		}
	}
	// While a restore runs, look again every few seconds. Once it's done
	// (or the server went away), wait for the restarted server, then sign
	// in: this session went with the database it was in.
	$effect(() => {
		if (data.step !== 'start' || !('restore' in data)) return;
		const status = data.restore?.status;
		if (status !== 'running' && status !== 'succeeded') return;
		if (status === 'succeeded') restarting = true;
		let since = Date.now();
		async function poll() {
			const now = await restoreStatus();
			if (!restarting) {
				if (now === 'running' || now === 'failed') {
					void invalidateAll();
				} else {
					restarting = true;
					since = Date.now();
				}
				return;
			}
			// The same process, after a blip: it's still going (or failed).
			if (now === 'running' || now === 'failed') {
				restarting = false;
				void invalidateAll();
			}
			// A new process knows of no restore.
			else if (now === 'idle') window.location.assign('/setup');
			else if (Date.now() - since > 120_000) restartSlow = true;
		}
		const timer = setInterval(() => void poll(), 3000);
		return () => clearInterval(timer);
	});
	let byKey = $derived(new Map((data.modules ?? []).map((m) => [m.key, m])));

	/** Modules picked in the form, so dependencies can be shown as they're chosen. */
	let picked = $state<string[]>([]);
	$effect(() => {
		if (data.modules) picked = data.modules.filter((m) => m.enabled).map((m) => m.key);
	});
	/** Modules that can be switched in this version. */
	let releasedModules = $derived((data.modules ?? []).filter((m) => m.released).map((m) => m.key));
	function neededBy(key: string): string[] {
		return (data.modules ?? [])
			.filter((m) => picked.includes(m.key) && m.requires.includes(key))
			.map((m) => m.name);
	}

	/** Built-in packs picked to install; installed ones stay checked and can't be picked. */
	let packPicks = $state<string[]>([]);
	let packChoices = $derived(
		(data.builtin ?? []).map((p) => p.key).filter((key) => !data.installed?.includes(key))
	);
	/** Registry packs picked to install, as the form's `registry|key|version` values. */
	let registryPicks = $state<string[]>([]);
	type Registry = NonNullable<typeof data.registries>[number];
	function registryChoices(registry: Registry): string[] {
		return registry.packs.flatMap((pack) => {
			const newest = pack.versions[0];
			return pack.installed || !newest
				? []
				: [`${registry.registry}|${pack.key}|${newest.version}`];
		});
	}

	/** Toggles one value in a list of picks. */
	function toggled(picks: string[], value: string, on: boolean): string[] {
		const rest = picks.filter((v) => v !== value);
		return on ? [...rest, value] : rest;
	}

	// The passkey step: the same ceremony as the profile's "Add a passkey".
	let passkeySupported = $state(true);
	let passkeyName = $state('Passkey');
	let passkeyPassword = $state('');
	let passkeyError = $state<string | null>(null);
	/** Recovery codes issued with the passkey, shown once before moving on. */
	let recoveryCodes = $state<string[] | null>(null);
	onMount(() => {
		passkeySupported = passkeysSupported();
	});

	async function addPasskey(event: SubmitEvent) {
		event.preventDefault();
		busy = true;
		passkeyError = null;
		try {
			const start = await postJson<{ ceremony: string; options: never; message?: string }>(
				'/profile/passkeys/options',
				{ password: passkeyPassword }
			);
			if (!start.ok) {
				passkeyError = start.data.message ?? 'Could not start adding a passkey.';
				return;
			}
			const credential = await createPasskey(start.data.options);
			const finish = await postJson<{ recoveryCodes?: string[] | null; message?: string }>(
				'/profile/passkeys',
				{ ceremony: start.data.ceremony, name: passkeyName, credential }
			);
			if (!finish.ok) {
				passkeyError = finish.data.message ?? 'Could not add the passkey.';
				return;
			}
			passkeyPassword = '';
			recoveryCodes = finish.data.recoveryCodes ?? [];
		} catch (error) {
			if (!isCancelled(error)) passkeyError = "Your browser couldn't create a passkey.";
		} finally {
			busy = false;
		}
	}

	const trustLabel: Record<string, string> = {
		trusted: 'Trusted',
		built_in: 'Built in',
		unknown_signer: 'Signed by an unknown key',
		unsigned: 'Unsigned'
	};
</script>

<!--
	"Select All" and "Clear All" for one list: `choices` are the values that
	can be picked (not installed, released, ...); `set` replaces the picks.
-->
{#snippet selectAll(
	what: string,
	choices: string[],
	picks: string[],
	set: (picks: string[]) => void
)}
	{@const count = choices.filter((c) => picks.includes(c)).length}
	{#if choices.length > 1}
		<div class="flex items-center justify-between gap-2 text-xs text-fg-muted">
			<span aria-live="polite">{count} of {choices.length} selected</span>
			<span class="flex gap-1">
				<Button
					size="sm"
					variant="ghost"
					aria-label="Select All {what}"
					disabled={count === choices.length}
					onclick={() => set([...picks.filter((p) => !choices.includes(p)), ...choices])}
				>
					Select All
				</Button>
				<Button
					size="sm"
					variant="ghost"
					aria-label="Clear All {what}"
					disabled={count === 0}
					onclick={() => set(picks.filter((p) => !choices.includes(p)))}
				>
					Clear All
				</Button>
			</span>
		</div>
	{/if}
{/snippet}

<svelte:head>
	<title>Set up Huxley</title>
</svelte:head>

<main class="flex min-h-screen justify-center bg-bg px-4 py-10">
	<div class="flex w-full max-w-2xl flex-col gap-6">
		<header class="flex flex-col items-center gap-3 text-center">
			<HuxleyMark size={40} />
			<h1 class="text-xl font-semibold text-fg">Set up Huxley</h1>
			<ol class="flex flex-wrap justify-center gap-2 text-xs" aria-label="Setup steps">
				{#each data.steps as step, i (step)}
					<li
						class="rounded-full px-2.5 py-1 {i === at
							? 'bg-accent text-accent-fg'
							: i < at
								? 'bg-success-soft text-success'
								: 'bg-surface-muted text-fg-muted'}"
						aria-current={i === at ? 'step' : undefined}
					>
						{i + 1}. {LABELS[step]}
					</li>
				{/each}
			</ol>
		</header>

		<section class="rounded-card border border-border bg-surface p-6 shadow-card">
			{#if message}
				<p role="alert" class="mb-4 text-sm text-danger">{message}</p>
			{/if}
			{#if failed.length}
				<div role="alert" class="mb-4 text-sm text-danger">
					<p>Some packs weren't installed:</p>
					<ul class="mt-1 list-disc pl-5">
						{#each failed as line (line)}<li>{line}</li>{/each}
					</ul>
				</div>
			{/if}

			{#if data.step === 'passkey'}
				<h2 class="text-lg font-semibold text-fg">Add a Passkey</h2>
				{#if recoveryCodes}
					<p class="mt-1 mb-4 text-sm text-fg-muted">
						Your passkey is ready: Huxley asks for it every time you sign in with your password.
					</p>
					{#if recoveryCodes.length}
						<div
							class="mb-4 rounded-control border border-warning/40 bg-warning-soft p-4"
							data-testid="recovery-codes"
						>
							<p class="text-sm font-medium text-fg">Save your recovery codes</p>
							<p class="mt-1 text-sm text-fg-muted">
								Each one signs you in once if you lose your passkey. They're shown only now: store
								them in your password manager.
							</p>
							<ul class="mt-3 grid grid-cols-2 gap-x-6 gap-y-1 font-mono text-sm text-fg">
								{#each recoveryCodes as code (code)}<li>{code}</li>{/each}
							</ul>
						</div>
					{/if}
					<div class="flex justify-end">
						<Button href="?step=account">Continue</Button>
					</div>
				{:else}
					<p class="mt-1 mb-4 text-sm text-fg-muted">
						Signing in to Huxley with a password always needs a passkey too: your fingerprint, face,
						device PIN or a security key. Add one to continue.
					</p>
					{#if 'passkeysEnabled' in data && !data.passkeysEnabled}
						<p role="alert" class="text-sm text-danger">
							Passkeys aren't available: this server's public URL isn't set.
						</p>
					{:else if !passkeySupported}
						<p role="alert" class="text-sm text-danger">
							This browser doesn't support passkeys. Continue setup in a current version of Chrome,
							Edge, Firefox or Safari.
						</p>
					{:else}
						<form class="flex flex-col gap-4" onsubmit={addPasskey}>
							<Field label="Passkey name" for="passkeyName" required>
								<Input
									id="passkeyName"
									name="name"
									bind:value={passkeyName}
									maxlength={100}
									required
								/>
							</Field>
							<Field label="Password you were given" for="passkeyPassword" required>
								<Input
									id="passkeyPassword"
									name="password"
									type="password"
									autocomplete="current-password"
									bind:value={passkeyPassword}
									required
								/>
							</Field>
							{#if passkeyError}<p role="alert" class="text-sm text-danger">{passkeyError}</p>{/if}
							<div class="flex justify-end">
								<Button type="submit" disabled={busy}>
									{busy ? 'Waiting for Your Device…' : 'Add a Passkey'}
								</Button>
							</div>
						</form>
					{/if}
				{/if}
			{:else if data.step === 'account'}
				<h2 class="text-lg font-semibold text-fg">Your Account</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					You're signed in as {data.user.email}. Tell us your name, and replace the password you
					were given with one only you know.
				</p>
				<form method="POST" action="?/account" use:enhance={pending} class="flex flex-col gap-4">
					<Field label="Your name" for="displayName" error={errors.displayName} required>
						<Input
							id="displayName"
							name="displayName"
							required
							maxlength={200}
							autocomplete="name"
							value={form && 'displayName' in form
								? String(form.displayName)
								: data.user.displayName}
						/>
					</Field>
					<Field
						label="Password you were given"
						for="currentPassword"
						error={errors.currentPassword}
						required
					>
						<Input
							id="currentPassword"
							name="currentPassword"
							type="password"
							required
							autocomplete="current-password"
						/>
					</Field>
					<Field label="New password" for="newPassword" error={errors.newPassword} required>
						<Input
							id="newPassword"
							name="newPassword"
							type="password"
							required
							autocomplete="new-password"
						/>
					</Field>
					<Field
						label="New password again"
						for="confirmPassword"
						error={errors.confirmPassword}
						required
					>
						<Input
							id="confirmPassword"
							name="confirmPassword"
							type="password"
							required
							autocomplete="new-password"
						/>
					</Field>
					{#if errors.form}<p role="alert" class="text-sm text-danger">{errors.form}</p>{/if}
					<div class="flex justify-end">
						<Button type="submit" disabled={busy}>Continue</Button>
					</div>
				</form>
			{:else if data.step === 'start'}
				{@const restore = 'restore' in data ? data.restore : null}
				{#if restore && restore.status !== 'idle'}
					<h2 class="text-lg font-semibold text-fg">Restore From Backup</h2>
					<ul aria-label="Restore progress" class="mt-3 flex flex-col gap-1 text-sm text-fg-muted">
						{#each restore.lines as line, i (i)}
							<li>{line}</li>
						{/each}
					</ul>
					{#if restarting}
						<p class="mt-3 text-sm text-fg">
							<Badge tone="info">Restarting</Badge> Restored. Huxley is restarting to read the restored
							database; this page goes on to sign-in when it's back. Sign in with an account from the
							backup.
						</p>
						{#if restartSlow}
							<p role="alert" class="mt-3 text-sm text-warning">
								Huxley hasn't come back yet. If it doesn't start again by itself, start it (every
								server process): it stops after a restore so it reads the restored database.
							</p>
						{/if}
					{:else if restore.status === 'running'}
						<p class="mt-3 text-sm text-fg">
							<Badge tone="info">Restoring</Badge> This can take a while for a big backup. Keep this page
							open; it updates by itself.
						</p>
					{:else if restore.status === 'failed'}
						<p role="alert" class="mt-3 text-sm text-danger">{restore.error}</p>
						<div class="mt-4 flex justify-end">
							<Button href="?step=company" variant="secondary">Start New Instead</Button>
						</div>
					{/if}
				{:else}
					<h2 class="text-lg font-semibold text-fg">Restore or Start New</h2>
					<p class="mt-1 mb-4 text-sm text-fg-muted">
						Start a new Huxley, or make this one the Huxley in a backup made with Settings →
						Backups.
					</p>
					<div class="mb-6 flex justify-end">
						<Button href="?step=company">Start New</Button>
					</div>
					<form
						method="POST"
						action="?/restore"
						use:enhance={pending}
						class="flex flex-col gap-4 border-t border-border pt-4"
						aria-label="Restore From Backup"
					>
						<h3 class="text-base font-semibold text-fg">Restore From Backup</h3>
						<p class="text-sm text-fg-muted">
							Everything here, including the account you just made, is replaced by what's in the
							backup. Afterwards you sign in with an account from the backup. Huxley first restores
							the backup into a scratch database to check it, so a wrong key or a missing file
							changes nothing. If the backup doesn't include its encryption keys, this server needs
							the old instance's key-encryption key.
						</p>
						<Field label="Storage" for="restore-provider">
							<select
								id="restore-provider"
								name="provider"
								bind:value={restoreProvider}
								class="rounded-control border border-border bg-surface px-3 py-2 text-sm"
							>
								<option value="s3">S3 or S3-Compatible</option>
								<option value="azure">Azure Blob Storage</option>
							</select>
						</Field>
						<Field
							label="Backup URL"
							for="restore-url"
							error={errors.url}
							hint={restoreProvider === 'azure'
								? 'az://container/huxley-backups/huxley-backup-….tar.gz.age'
								: 's3://bucket/huxley-backups/huxley-backup-….tar.gz.age'}
							required
						>
							<Input id="restore-url" name="url" required value={restoreValue('url')} />
						</Field>
						{#if restoreProvider === 'azure'}
							<Field label="Account Name" for="restore-account">
								<Input
									id="restore-account"
									name="accountName"
									value={restoreValue('accountName')}
								/>
							</Field>
							<Field label="Account Key" for="restore-account-key">
								<Input id="restore-account-key" name="accountKey" type="password" />
							</Field>
						{:else}
							<Field label="Access Key ID" for="restore-key-id">
								<Input id="restore-key-id" name="accessKeyId" value={restoreValue('accessKeyId')} />
							</Field>
							<Field label="Secret Access Key" for="restore-secret">
								<Input id="restore-secret" name="secretAccessKey" type="password" />
							</Field>
							<Field label="Region" for="restore-region" hint="Such as eu-central-1">
								<Input id="restore-region" name="region" value={restoreValue('region')} />
							</Field>
							<Field label="Endpoint" for="restore-endpoint" hint="Empty for AWS">
								<Input id="restore-endpoint" name="endpoint" value={restoreValue('endpoint')} />
							</Field>
						{/if}
						<Field
							label="Private Key"
							for="restore-identity"
							error={errors.privateKey}
							hint="The backup's AGE-SECRET-KEY-…, from the key file you keep offline. It's used for this restore only."
							required
						>
							<textarea
								id="restore-identity"
								name="privateKey"
								required
								rows="3"
								autocomplete="off"
								spellcheck="false"
								class="rounded-control border border-border bg-surface px-3 py-2 font-mono text-xs"
							></textarea>
						</Field>
						<label class="flex items-center gap-2 text-sm">
							<input type="checkbox" name="includeFiles" checked />
							Restore Stored Files
						</label>
						<label class="flex items-center gap-2 text-sm">
							<input type="checkbox" name="confirm" />
							Replace everything here with the backup
						</label>
						{#if errors.confirm}<p role="alert" class="text-sm text-danger">
								{errors.confirm}
							</p>{/if}
						{#if errors.form}<p role="alert" class="text-sm text-danger">{errors.form}</p>{/if}
						<div class="flex justify-end">
							<Button type="submit" variant="secondary" disabled={busy}>Restore From Backup</Button>
						</div>
					</form>
				{/if}
			{:else if data.step === 'company' && data.company}
				<h2 class="text-lg font-semibold text-fg">Your Company</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					The organization at the top of Huxley: your MSP, or the company that owns it. Clients go
					below it.
				</p>
				<form method="POST" action="?/company" use:enhance={pending} class="flex flex-col gap-4">
					<Field label="Company name" for="name" required>
						<Input id="name" name="name" required maxlength={200} value={data.company.name} />
					</Field>
					<div class="flex justify-end">
						<Button type="submit" disabled={busy}>Continue</Button>
					</div>
				</form>
			{:else if data.step === 'email'}
				<h2 class="text-lg font-semibold text-fg">Email</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					How Huxley sends password resets, invitations and notifications. Send yourself a test
					email to check the settings, then continue. You can change this later under Settings →
					Email.
				</p>
				<EmailSettingsForm
					saved={data.emailSettings}
					result={emailResult}
					testTo={data.user.email}
					saveAction="?step=email&/email"
					testAction="?step=email&/emailTest"
					saveLabel="Save and Continue"
				>
					{#snippet before()}
						<Button variant="ghost" href="?step=company">Back</Button>
					{/snippet}
				</EmailSettingsForm>
			{:else if data.step === 'modules' && data.modules}
				<h2 class="text-lg font-semibold text-fg">Modules</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					The automation engine is always on. Pick what else to use; modules another one needs are
					turned on with it. You can change this later under Settings → Modules.
				</p>
				<form method="POST" action="?/modules" use:enhance={pending} class="flex flex-col gap-4">
					{@render selectAll('Modules', releasedModules, picked, (next) => (picked = next))}
					<ul class="flex flex-col divide-y divide-border" aria-label="Modules">
						{#each data.modules as m (m.key)}
							{@const needed = neededBy(m.key)}
							<li class="flex items-start gap-3 py-3 first:pt-0 last:pb-0">
								<Switch
									id="module-{m.key}"
									name="module"
									value={m.key}
									bind:checked={
										() => picked.includes(m.key),
										(on: boolean) => (picked = toggled(picked, m.key, on))
									}
									disabled={!m.released}
									class="mt-0.5"
								/>
								<label for="module-{m.key}" class="min-w-0 text-sm">
									<span class="font-medium text-fg">{m.name}</span>
									{#if !m.released}<Badge tone="neutral">Not in this version</Badge>{/if}
									<span class="block text-xs text-fg-muted">{m.description}</span>
									{#if m.requires.length}
										<span class="block text-xs text-fg-subtle">
											Requires {m.requires.map((k) => byKey.get(k)?.name ?? k).join(', ')}
										</span>
									{/if}
									{#if needed.length && !picked.includes(m.key)}
										<span class="block text-xs text-warning">
											Turned on anyway: {needed.join(', ')} needs it.
										</span>
									{/if}
								</label>
							</li>
						{/each}
					</ul>
					<div class="flex justify-between">
						<Button variant="ghost" href="?step=email">Back</Button>
						<Button type="submit" disabled={busy}>Continue</Button>
					</div>
				</form>
			{:else if data.step === 'packs' && data.builtin}
				<h2 class="text-lg font-semibold text-fg">Built-In Packs</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					Workflows and content that ship with Huxley, installed at your company. Their workflows
					arrive in the System folder, published with their triggers off: switch them on when you're
					ready. More are under Settings → Packs.
				</p>
				<form method="POST" action="?/packs" use:enhance={pending} class="flex flex-col gap-4">
					{@render selectAll(
						'Built-in Packs',
						packChoices,
						packPicks,
						(next) => (packPicks = next)
					)}
					<ul class="flex flex-col divide-y divide-border" aria-label="Built-in packs">
						{#each data.builtin as pack (pack.key)}
							{@const installed = data.installed?.includes(pack.key)}
							<li class="flex items-start gap-3 py-3 first:pt-0 last:pb-0">
								<input
									id="pack-{pack.key}"
									type="checkbox"
									name="pack"
									value={pack.key}
									disabled={installed}
									bind:checked={
										() => installed || packPicks.includes(pack.key),
										(on: boolean) => (packPicks = toggled(packPicks, pack.key, on))
									}
									class="mt-1"
								/>
								<label for="pack-{pack.key}" class="min-w-0 text-sm">
									<span class="font-medium text-fg">{pack.name}</span>
									{#if installed}<Badge tone="success">Installed</Badge>{/if}
									<span class="block text-xs text-fg-muted">{pack.description}</span>
								</label>
							</li>
						{/each}
					</ul>
					<div class="flex justify-between">
						<Button variant="ghost" href="?step=modules">Back</Button>
						<Button type="submit" disabled={busy}>{busy ? 'Installing…' : 'Continue'}</Button>
					</div>
				</form>
			{:else if data.step === 'registry' && data.registries}
				<h2 class="text-lg font-semibold text-fg">From a Registry</h2>
				{#if data.registries.length === 0}
					<p class="mt-1 mb-4 text-sm text-fg-muted">
						Integrations (Microsoft 365, Slack, QuickBooks Online, Xero, ConnectWise Automate,
						ImmyBot and more) come as packs from a pack registry. None is configured. An
						administrator can add one, such as
						<a href="https://packs.usehuxley.io" class="text-accent hover:underline" rel="external">
							packs.usehuxley.io
						</a>, with <code>packs.registries</code> and <code>packs.trusted_keys</code> in the
						configuration (see
						<a
							href="https://docs.usehuxley.io/packs#from-a-registry"
							class="text-accent hover:underline"
							rel="external"
						>
							Packs
						</a>). You can also upload a pack's <code>.hxpack</code> later under Settings → Packs.
					</p>
					<form
						method="POST"
						action="?/registry"
						use:enhance={pending}
						class="flex justify-between"
					>
						<Button variant="ghost" href="?step=packs">Back</Button>
						<Button type="submit" disabled={busy}>Continue</Button>
					</form>
				{:else}
					<p class="mt-1 mb-4 text-sm text-fg-muted">
						Integrations and other packs from your configured registries, installed at your company.
						Check who signed each one before installing it.
					</p>
					<form method="POST" action="?/registry" use:enhance={pending} class="flex flex-col gap-4">
						{#each data.registries as registry (registry.registry)}
							<div>
								<h3 class="text-sm font-medium text-fg">{registry.name}</h3>
								{#if registry.error}
									<p role="alert" class="text-sm text-danger">Couldn't read it: {registry.error}</p>
								{:else}
									<div class="mt-2">
										{@render selectAll(
											`${registry.name} Packs`,
											registryChoices(registry),
											registryPicks,
											(next) => (registryPicks = next)
										)}
									</div>
									<ul
										class="mt-2 flex flex-col divide-y divide-border"
										aria-label="{registry.name} packs"
									>
										{#each registry.packs as pack (pack.key)}
											{@const newest = pack.versions[0]}
											{@const value = `${registry.registry}|${pack.key}|${newest?.version}`}
											<li class="flex items-start gap-3 py-3 first:pt-0 last:pb-0">
												<input
													id="reg-{registry.registry}-{pack.key}"
													type="checkbox"
													name="pack"
													{value}
													disabled={Boolean(pack.installed) || !newest}
													bind:checked={
														() => Boolean(pack.installed) || registryPicks.includes(value),
														(on: boolean) => (registryPicks = toggled(registryPicks, value, on))
													}
													class="mt-1"
												/>
												<label for="reg-{registry.registry}-{pack.key}" class="min-w-0 text-sm">
													<span class="font-medium text-fg">{pack.name}</span>
													<Badge tone={pack.trusted ? 'success' : 'warning'}>
														{pack.trusted
															? trustLabel.trusted
															: newest?.signedBy
																? trustLabel.unknown_signer
																: trustLabel.unsigned}
													</Badge>
													{#if pack.installed}<Badge tone="success">Installed</Badge>{/if}
													<span class="block text-xs text-fg-muted">{pack.description}</span>
													{#if newest?.contents.integrations?.length}
														<span class="block text-xs text-fg-subtle">
															Adds integrations: {newest.contents.integrations.join(', ')}
														</span>
													{/if}
												</label>
											</li>
										{/each}
									</ul>
								{/if}
							</div>
						{/each}
						<div class="flex justify-between">
							<Button variant="ghost" href="?step=packs">Back</Button>
							<Button type="submit" disabled={busy}>{busy ? 'Installing…' : 'Continue'}</Button>
						</div>
					</form>
				{/if}
			{:else if data.step === 'finish'}
				<h2 class="text-lg font-semibold text-fg">You're set up</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					Next: add your clients, connect your integrations under Integrations, and publish the
					workflows you installed. Everything here can be changed later under Settings.
				</p>
				<form method="POST" action="?/finish" use:enhance={pending} class="flex justify-between">
					<Button variant="ghost" href="?step=registry">Back</Button>
					<Button type="submit" disabled={busy}>Go to Huxley</Button>
				</form>
			{/if}
		</section>
	</div>
</main>
