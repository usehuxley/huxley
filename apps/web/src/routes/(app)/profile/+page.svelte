<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { enhance } from '#lib/enhance.ts';
	import { invalidateAll } from '$app/navigation';
	import { onMount } from 'svelte';
	import { Badge, Button, Card, Field, Input, toast } from '@usehuxley/ui';
	import { page } from '$app/state';
	import {
		createPasskey,
		isCancelled,
		passkeysSupported,
		postJson,
		signInAgainError,
		signInAgainHref
	} from '#lib/passkey.ts';
	import TokensCard from '#lib/tokens/TokensCard.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	let passwordErrors = $derived(
		(form?.password && 'errors' in form.password ? form.password.errors : {}) as Record<
			string,
			string
		>
	);

	type MfaForm = { error?: string; recoveryCodes?: string[] };
	let mfaForm = $derived((form && 'mfa' in form ? form.mfa : {}) as MfaForm);
	let removeError = $derived(
		form && 'passkeys' in form && form.passkeys && 'error' in form.passkeys
			? String(form.passkeys.error)
			: null
	);

	let tokenForm = $derived(
		(form && 'tokens' in form ? form.tokens : {}) as {
			created?: { name: string; secret: string };
			error?: string;
		}
	);
	let passkeySupported = $state(false);
	let passkeyName = $state('Passkey');
	let passkeyPassword = $state('');
	let addingPasskey = $state(false);
	let passkeyError = $state<string | null>(null);
	/** The last try needs a fresher single sign-on: offer "Sign In Again". */
	let signInAgain = $state(false);
	/** Back from "Sign In Again": `1`, or why it failed. */
	let signedInAgain = $derived(page.url.searchParams.get('sign_in_again'));
	/** Recovery codes issued with a first passkey, shown once. */
	let passkeyCodes = $state<string[] | null>(null);
	let shownCodes = $derived(passkeyCodes ?? mfaForm.recoveryCodes ?? null);

	onMount(() => {
		passkeySupported = passkeysSupported();
	});

	async function addPasskey(event: SubmitEvent) {
		event.preventDefault();
		addingPasskey = true;
		passkeyError = null;
		signInAgain = false;
		try {
			const start = await postJson<{
				ceremony: string;
				options: never;
				message?: string;
				reason?: string;
			}>('/profile/passkeys/options', { password: passkeyPassword });
			if (!start.ok) {
				signInAgain = start.data.reason === 'sign-in-too-old' && !!data.user.ssoProvider;
				passkeyError = signInAgain
					? 'Adding a passkey needs a sign-in from the last 5 minutes. Sign in again, or enter your password.'
					: (start.data.message ?? 'Could not start adding a passkey.');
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
			passkeyCodes = finish.data.recoveryCodes ?? null;
			passkeyPassword = '';
			toast.push({ title: 'Passkey added', tone: 'success' });
			await invalidateAll();
		} catch (error) {
			if (!isCancelled(error)) passkeyError = "Your browser couldn't create a passkey.";
		} finally {
			addingPasskey = false;
		}
	}

	const dateFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
	const formatDate = (iso: string | null | undefined) =>
		iso ? dateFormat.format(new Date(iso)) : '—';

	/** A short, readable label for a user agent string. */
	function device(userAgent: string | null | undefined): string {
		if (!userAgent) return 'Unknown device';
		const browser = /Edg\//.test(userAgent)
			? 'Edge'
			: /Firefox\//.test(userAgent)
				? 'Firefox'
				: /Chrome\//.test(userAgent)
					? 'Chrome'
					: /Safari\//.test(userAgent)
						? 'Safari'
						: 'Browser';
		const os = /Windows/.test(userAgent)
			? 'Windows'
			: /Mac OS X/.test(userAgent)
				? 'macOS'
				: /Android/.test(userAgent)
					? 'Android'
					: /iPhone|iPad/.test(userAgent)
						? 'iOS'
						: /Linux/.test(userAgent)
							? 'Linux'
							: '';
		return os ? `${browser} on ${os}` : browser;
	}
</script>

<PageTitle title="Profile" />

<div class="flex flex-col gap-6">
	<div class="flex items-start justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Your Profile</h1>
			<p class="mt-1 text-fg-muted">
				Manage your password, passkeys, recovery codes, notifications, API tokens, connected apps,
				and where you're signed in.
			</p>
		</div>
		<!-- On phones the top bar has no Sign out: it's here. -->
		<form method="POST" action="/logout" class="shrink-0 sm:hidden">
			<Button type="submit">Sign Out of Huxley</Button>
		</form>
	</div>

	{#if data.user.activeModules.includes('workforce')}
		<Card
			title="Skills and Certifications"
			description="Rate your skills and keep your certifications current: they help send you the right work."
		>
			<a
				href={resolve('/(app)/people/[id]', { id: data.user.id })}
				class="text-sm font-medium text-accent hover:underline"
			>
				Your Skills and Certifications →
			</a>
		</Card>
	{/if}

	<Card title="Email" description={data.user.email}>
		{#snippet actions()}
			<Badge tone={data.user.emailVerified ? 'success' : 'warning'}>
				{data.user.emailVerified ? 'Verified' : 'Not verified'}
			</Badge>
		{/snippet}
		{#if form && 'verification' in form && form.verification && 'sent' in form.verification}
			<p role="status" class="text-sm text-fg">Check your inbox for a verification link.</p>
		{:else if !data.user.emailVerified && data.emailEnabled}
			<form method="POST" action="?/sendVerification" use:enhance>
				<Button type="submit" size="sm">Send Verification Email</Button>
			</form>
		{:else if !data.user.emailVerified}
			<p class="text-sm text-fg-muted">Email isn't set up on this server yet.</p>
		{:else}
			<p class="text-sm text-fg-muted">Password resets and notifications go here.</p>
		{/if}
	</Card>

	{#if data.notificationPreferences.length > 0}
		<div id="notifications" class="scroll-mt-4">
			<Card
				title="Notifications"
				description="How you're notified. Security notices always come both ways."
			>
				<ul class="flex flex-col divide-y divide-border" aria-label="Notification settings">
					{#each data.notificationPreferences as pref (pref.kind)}
						<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<p class="flex items-center gap-2 text-sm text-fg">
								{pref.description}
								{#if pref.mandatory}<Badge>Always on</Badge>{/if}
							</p>
							<form
								method="POST"
								action="?/notificationPreference"
								class="flex items-center gap-4 text-sm"
								use:enhance={() =>
									async ({ result, update }) => {
										await update({ reset: false });
										if (result.type === 'failure')
											toast.push({ title: 'Could not save.', tone: 'danger' });
									}}
							>
								<input type="hidden" name="kind" value={pref.kind} />
								<label class="flex items-center gap-1.5">
									<input
										type="checkbox"
										name="inApp"
										checked={pref.inApp}
										disabled={pref.mandatory}
										aria-label="In Huxley: {pref.description}"
										onchange={(e) => e.currentTarget.form?.requestSubmit()}
									/> In Huxley
								</label>
								<label class="flex items-center gap-1.5">
									<input
										type="checkbox"
										name="email"
										checked={pref.email}
										disabled={pref.mandatory}
										aria-label="Email: {pref.description}"
										onchange={(e) => e.currentTarget.form?.requestSubmit()}
									/> Email
								</label>
							</form>
						</li>
					{/each}
				</ul>
			</Card>
		</div>
	{/if}

	<Card title="Change Password" description="Changing it signs you out everywhere else.">
		<form
			method="POST"
			action="?/changePassword"
			class="flex max-w-sm flex-col gap-4"
			use:enhance={() =>
				async ({ result, update }) => {
					await update();
					if (result.type === 'success') {
						toast.push({ title: 'Password changed', tone: 'success' });
					}
				}}
		>
			{#if passwordErrors.form}
				<p role="alert" class="text-sm text-danger">{passwordErrors.form}</p>
			{/if}
			<Field label="Current password" for="currentPassword" error={passwordErrors.currentPassword}>
				<Input
					id="currentPassword"
					name="currentPassword"
					type="password"
					autocomplete="current-password"
					required
					invalid={!!passwordErrors.currentPassword}
				/>
			</Field>
			<Field
				label="New password"
				for="newPassword"
				hint="At least 12 characters. A passphrase works well."
				error={passwordErrors.newPassword}
			>
				<Input
					id="newPassword"
					name="newPassword"
					type="password"
					autocomplete="new-password"
					minlength={12}
					required
					invalid={!!passwordErrors.newPassword}
				/>
			</Field>
			<Field
				label="Confirm new password"
				for="confirmPassword"
				error={passwordErrors.confirmPassword}
			>
				<Input
					id="confirmPassword"
					name="confirmPassword"
					type="password"
					autocomplete="new-password"
					required
					invalid={!!passwordErrors.confirmPassword}
				/>
			</Field>
			<div><Button type="submit" variant="primary">Change Password</Button></div>
		</form>
	</Card>

	<Card
		title="Passkeys"
		description="Your fingerprint, face, device PIN or a security key. Huxley asks for one after your password, and you can also sign in with one alone. Add a second one in case you lose a device."
	>
		<div class="flex flex-col gap-4">
			{#if passkeyError ?? removeError ?? signInAgainError(signedInAgain, data.user.ssoProviderName)}
				<p role="alert" class="text-sm text-danger">
					{passkeyError ??
						removeError ??
						signInAgainError(signedInAgain, data.user.ssoProviderName)}
				</p>
			{:else if signedInAgain === '1'}
				<p role="status" class="text-sm text-fg">
					You're signed in again: add your passkey within 5 minutes.
				</p>
			{/if}
			{#if signInAgain && data.user.ssoProvider}
				<div>
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route that redirects to the provider. -->
					<Button
						href={signInAgainHref(data.user.ssoProvider, '/profile?sign_in_again=1')}
						data-sveltekit-reload
					>
						Sign In Again
					</Button>
				</div>
			{/if}
			{#if data.passkeys.length > 0}
				<ul class="flex flex-col divide-y divide-border">
					{#each data.passkeys as passkey (passkey.id)}
						<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<div class="min-w-0">
								<p class="text-sm font-medium text-fg">{passkey.name}</p>
								<p class="mt-0.5 text-sm text-fg-muted">
									Added {formatDate(passkey.createdAt)} · Last used {formatDate(passkey.lastUsedAt)}
								</p>
							</div>
							<form method="POST" action="?/deletePasskey" use:enhance>
								<input type="hidden" name="id" value={passkey.id} />
								<Button type="submit" size="sm" aria-label="Remove {passkey.name}">Remove</Button>
							</form>
						</li>
					{/each}
				</ul>
			{/if}
			{#if !data.passkeysEnabled}
				<p class="text-sm text-fg-muted">
					Passkeys aren't available: an administrator needs to set this server's public URL.
				</p>
			{:else if !passkeySupported}
				<p class="text-sm text-fg-muted">This browser doesn't support passkeys.</p>
			{:else}
				<form class="flex flex-wrap items-end gap-2" onsubmit={addPasskey}>
					<Field label="Name" for="passkeyName">
						<Input id="passkeyName" name="name" bind:value={passkeyName} maxlength={100} required />
					</Field>
					<Field
						label="Password"
						for="passkeyPassword"
						hint={data.user.passwordSession
							? undefined
							: 'Not needed within 5 minutes of signing in with single sign-on.'}
					>
						<Input
							id="passkeyPassword"
							name="password"
							type="password"
							autocomplete="current-password"
							bind:value={passkeyPassword}
							required={data.user.passwordSession}
						/>
					</Field>
					<Button type="submit" variant="primary" disabled={addingPasskey}>
						{addingPasskey ? 'Waiting for Your Device…' : 'Add a Passkey'}
					</Button>
				</form>
			{/if}
		</div>
	</Card>

	{#if shownCodes || data.mfa.passkeys > 0}
		<Card
			title="Recovery Codes"
			description="Each code signs you in once if you lose your passkeys."
		>
			{#if mfaForm.error}
				<p role="alert" class="mb-4 text-sm text-danger">{mfaForm.error}</p>
			{/if}
			<div class="flex flex-col gap-4">
				{#if shownCodes}
					<div class="rounded-control border border-warning/40 bg-warning-soft p-4">
						<p class="text-sm font-medium text-fg">Save your recovery codes</p>
						<p class="mt-1 text-sm text-fg-muted">
							They're shown only now: store them in your password manager.
						</p>
						<ul class="mt-3 grid grid-cols-2 gap-x-6 gap-y-1 font-mono text-sm text-fg">
							{#each shownCodes as code (code)}
								<li>{code}</li>
							{/each}
						</ul>
					</div>
				{/if}
				<p class="text-sm text-fg">
					{data.mfa.recoveryCodesRemaining} recovery code{data.mfa.recoveryCodesRemaining === 1
						? ''
						: 's'} left
				</p>
				<form method="POST" action="?/regenerateCodes" class="flex items-end gap-2" use:enhance>
					<Field label="Password" for="regenPassword">
						<Input
							id="regenPassword"
							name="password"
							type="password"
							autocomplete="current-password"
							required
						/>
					</Field>
					<Button type="submit">New Recovery Codes</Button>
				</form>
			</div>
		</Card>
	{/if}

	<TokensCard
		tokens={data.tokens}
		permissions={data.permissions}
		created={tokenForm.created ?? null}
		error={tokenForm.error ?? null}
		description="Personal access tokens act as you from scripts and tools, limited to what you choose. Each expires within a year."
	/>

	<Card
		title="Connected Apps"
		description="Apps you approved to act as you, such as AI clients using Huxley's MCP server. Disconnecting one stops it at once."
	>
		{#if data.connectedApps.length === 0}
			<p class="text-sm text-fg-muted">No apps are connected.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Connected apps">
				{#each data.connectedApps as app (app.id)}
					<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex items-center gap-2 text-sm font-medium text-fg">
								{app.name}
								<Badge>
									{app.scopes.includes('*') ? 'Full access' : `${app.scopes.length} permissions`}
								</Badge>
							</p>
							<p class="mt-0.5 text-sm text-fg-muted">
								Connected {formatDate(app.connectedAt)} · {app.lastUsedAt
									? `Last used ${formatDate(app.lastUsedAt)}${app.lastUsedIp ? ` from ${app.lastUsedIp}` : ''}`
									: 'Not used yet'}
							</p>
						</div>
						<form method="POST" action="?/disconnectApp" use:enhance>
							<input type="hidden" name="id" value={app.id} />
							<Button type="submit" size="sm">Disconnect</Button>
						</form>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	<Card title="Active Sessions" description="Devices currently signed in to your account.">
		<ul class="flex flex-col divide-y divide-border">
			{#each data.sessions as session (session.id)}
				<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
					<div class="min-w-0">
						<p class="flex items-center gap-2 text-sm font-medium text-fg">
							{device(session.userAgent)}
							{#if session.current}<Badge tone="accent">This device</Badge>{/if}
						</p>
						<p class="mt-0.5 text-sm text-fg-muted">
							{session.ip ?? 'Unknown address'} · Last active {formatDate(
								session.lastSeenAt ?? session.createdAt
							)}
						</p>
					</div>
					{#if !session.current}
						<form method="POST" action="?/revokeSession" use:enhance>
							<input type="hidden" name="id" value={session.id} />
							<Button type="submit" size="sm">Sign Out</Button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
	</Card>
</div>
