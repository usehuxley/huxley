<script lang="ts">
	import { enhance } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { onMount } from 'svelte';
	import { Button, Card, Field, Input } from '@usehuxley/ui';
	import { createPasskey, isCancelled, passkeysSupported, postJson } from '#lib/passkey.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	let setup = $derived(form && 'setup' in form ? form.setup : undefined);
	let message = $derived(form && 'message' in form ? form.message : undefined);
	/** Recovery codes from a first passkey, shown once. */
	let passkeyCodes = $state<string[] | null>(null);
	let codes = $derived(
		passkeyCodes ?? (form && 'recoveryCodes' in form ? form.recoveryCodes : undefined)
	);
	let supported = $state(false);
	let passkeyName = $state('Passkey');
	let adding = $state(false);
	let passkeyError = $state<string | null>(null);

	onMount(() => {
		supported = passkeysSupported();
	});

	async function addPasskey(event: SubmitEvent) {
		event.preventDefault();
		adding = true;
		passkeyError = null;
		try {
			const start = await postJson<{ ceremony: string; options: never; detail?: string }>(
				'/profile/security/passkeys/options'
			);
			if (!start.ok) {
				passkeyError = start.data.detail ?? 'Could not start adding a passkey.';
				return;
			}
			const credential = await createPasskey(start.data.options);
			const done = await postJson<{
				recoveryCodes?: string[] | null;
				detail?: string;
				errors?: { message: string }[];
			}>('/profile/security/passkeys', {
				ceremony: start.data.ceremony,
				name: passkeyName,
				credential
			});
			if (!done.ok) {
				passkeyError =
					done.data.errors?.[0]?.message ?? done.data.detail ?? 'Could not add the passkey.';
				return;
			}
			passkeyCodes = done.data.recoveryCodes ?? null;
			await invalidateAll();
		} catch (error) {
			if (!isCancelled(error)) passkeyError = 'Your browser couldn’t create a passkey.';
		} finally {
			adding = false;
		}
	}

	const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
</script>

<svelte:head>
	<title>Two-factor sign-in · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-2xl flex-col gap-6">
	<h1 class="text-2xl font-semibold text-fg">Two-factor sign-in</h1>
	{#if data.me.mfaSetupRequired && !codes}
		<p
			class="rounded-card border border-warning/40 bg-warning/10 p-3 text-sm text-fg"
			role="status"
			data-testid="mfa-required"
		>
			Signing in with a link or password needs a second step: add a passkey or an authenticator app
			to continue.
		</p>
	{/if}

	{#if codes}
		<Card
			title="Your recovery codes"
			description="Keep them somewhere safe. Each signs you in once if you lose your device. They won’t be shown again."
		>
			<ul class="grid grid-cols-2 gap-2 font-mono text-sm text-fg" aria-label="Recovery codes">
				{#each codes as c (c)}<li>{c}</li>{/each}
			</ul>
			<a href={resolve('/(portal)')} class="mt-4 inline-block text-sm text-accent hover:underline">
				Done
			</a>
		</Card>
	{/if}

	<Card
		title="Passkeys"
		description="Your fingerprint, face, device PIN or a security key, asked for after your link or password."
	>
		<div class="flex flex-col gap-4">
			{#if data.passkeys.length > 0}
				<ul class="flex flex-col divide-y divide-border" aria-label="Passkeys">
					{#each data.passkeys as passkey (passkey.id)}
						<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<div class="min-w-0">
								<p class="text-sm font-medium text-fg">{passkey.name}</p>
								<p class="text-sm text-fg-muted">
									Added {dateFormat.format(new Date(passkey.createdAt))}
								</p>
							</div>
							<form method="POST" action="?/removePasskey" use:enhance>
								<input type="hidden" name="id" value={passkey.id} />
								<Button type="submit" size="sm" aria-label="Remove {passkey.name}">Remove</Button>
							</form>
						</li>
					{/each}
				</ul>
			{/if}
			{#if !supported}
				<p class="text-sm text-fg-muted">This browser doesn’t support passkeys.</p>
			{:else}
				<form class="flex flex-wrap items-end gap-2" onsubmit={addPasskey}>
					<Field label="Name" for="passkeyName">
						<Input id="passkeyName" bind:value={passkeyName} maxlength={100} required />
					</Field>
					<Button type="submit" variant="primary" disabled={adding}>
						{adding ? 'Waiting for Your Device…' : 'Add a Passkey'}
					</Button>
				</form>
			{/if}
			{#if passkeyError}<p class="text-sm text-danger" role="alert">{passkeyError}</p>{/if}
		</div>
	</Card>

	{#if data.mfa.totp}
		<Card
			title="Authenticator app: on"
			description="You can enter a code from your authenticator app when you sign in."
		>
			{#if data.mfa.passkeys > 0}
				<form method="POST" action="?/disable" class="flex flex-wrap items-end gap-3" use:enhance>
					<Field label="Code" for="off-code">
						<Input id="off-code" name="code" autocomplete="one-time-code" required class="w-40" />
					</Field>
					<Button type="submit" variant="danger">Remove the App</Button>
				</form>
			{:else}
				<p class="text-sm text-fg-muted">
					It’s your only second step, so it stays. Add a passkey to be able to remove it.
				</p>
			{/if}
		</Card>
	{:else if setup}
		<Card
			title="Scan this with your authenticator app"
			description="Microsoft Authenticator, Google Authenticator, 1Password and others work."
		>
			<div class="flex flex-col gap-4 sm:flex-row sm:items-start">
				<!-- eslint-disable-next-line svelte/no-at-html-tags -- a QR code SVG we rendered -->
				<div class="w-44 shrink-0 rounded bg-white p-2" aria-label="QR code">{@html setup.qr}</div>
				<div class="flex flex-col gap-3">
					<p class="text-sm text-fg-muted">
						Or type this key: <code class="font-mono break-all text-fg">{setup.secret}</code>
					</p>
					<form method="POST" action="?/confirm" class="flex flex-wrap items-end gap-3" use:enhance>
						<input type="hidden" name="secret" value={setup.secret} />
						<input type="hidden" name="qr" value={setup.qr} />
						<Field label="Code from the app" for="setup-code">
							<Input
								id="setup-code"
								name="code"
								autocomplete="one-time-code"
								inputmode="numeric"
								required
								class="w-40"
							/>
						</Field>
						<Button type="submit" variant="primary">Turn On</Button>
					</form>
				</div>
			</div>
		</Card>
	{:else}
		<Card
			title={form && 'disabled' in form ? 'Authenticator app: removed' : 'Authenticator app'}
			description="Or use a six-digit code from an authenticator app on your phone."
		>
			<form method="POST" action="?/begin" use:enhance>
				<Button type="submit" variant={data.mfa.enabled ? 'secondary' : 'primary'}>
					Set up an Authenticator App
				</Button>
			</form>
		</Card>
	{/if}

	{#if data.mfa.enabled}
		<Card title="Recovery codes" description="Each signs you in once if you lose your device.">
			<p class="text-sm text-fg-muted">{data.mfa.recoveryCodesLeft} recovery codes left.</p>
			<form method="POST" action="?/regenerate" class="mt-3" use:enhance>
				<Button type="submit" variant="secondary" size="sm">Replace Recovery Codes</Button>
			</form>
		</Card>
	{/if}
	{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
</div>
