<script lang="ts">
	import { onMount } from 'svelte';
	import { Button, Field, GridBackdrop, Input } from '@usehuxley/ui';
	import PageTitle from '#lib/PageTitle.svelte';
	import SignInMark from '#lib/SignInMark.svelte';
	import { platformName } from '#lib/platform.ts';
	import { page } from '$app/state';
	import {
		createPasskey,
		passkeysSupported,
		postJson,
		signInAgainError,
		signInAgainHref
	} from '#lib/passkey.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	type Step = 'welcome' | 'name' | 'create' | 'done';
	const STEPS: { key: Step; label: string }[] = [
		{ key: 'welcome', label: 'Welcome' },
		{ key: 'name', label: 'Name It' },
		{ key: 'create', label: 'Create It' },
		{ key: 'done', label: 'Done' }
	];
	/** Back from "Sign In Again" (`1`, or why it failed): carry on naming it. */
	const signedInAgain = page.url.searchParams.get('sign_in_again');
	let step = $state<Step>(signedInAgain ? 'name' : 'welcome');
	let at = $derived(STEPS.findIndex((s) => s.key === step));

	/** Checked once the page runs in the browser; true until then so nothing flashes. */
	let supported = $state(true);
	let name = $state('Passkey');
	let password = $state('');
	/** What went wrong at the last try, shown on the "Create It" step with Try Again. */
	let problem = $state<{ title: string; detail: string; signInAgain?: boolean } | null>(null);
	/** "Sign In Again" returns here, to the same `next`. */
	let againHref = $derived(
		data.user.ssoProvider
			? signInAgainHref(
					data.user.ssoProvider,
					`/passkey-setup?next=${encodeURIComponent(data.next)}&sign_in_again=1`
				)
			: null
	);
	/** A wrong or missing password: shown by its field on the "Name It" step. */
	let passwordError = $state<string | null>(null);
	let recoveryCodes = $state<string[]>([]);

	onMount(() => {
		supported = passkeysSupported();
		name = deviceName(navigator.userAgent);
	});

	/** A starting name for the passkey, like "Chrome on Windows". */
	function deviceName(userAgent: string): string {
		const browser = /Edg\//.test(userAgent)
			? 'Edge'
			: /Firefox\//.test(userAgent)
				? 'Firefox'
				: /Chrome\//.test(userAgent)
					? 'Chrome'
					: /Safari\//.test(userAgent)
						? 'Safari'
						: '';
		const os = /Windows/.test(userAgent)
			? 'Windows'
			: /iPhone|iPad/.test(userAgent)
				? 'iPhone'
				: /Mac OS X/.test(userAgent)
					? 'Mac'
					: /Android/.test(userAgent)
						? 'Android'
						: /Linux/.test(userAgent)
							? 'Linux'
							: '';
		if (browser && os) return `${browser} on ${os}`;
		return browser || os || 'Passkey';
	}

	/** Explains a failed `navigator.credentials.create()`. */
	function browserProblem(error: unknown): { title: string; detail: string } {
		const kind = error instanceof DOMException ? error.name : '';
		if (kind === 'NotAllowedError') {
			return {
				title: 'The Passkey Wasn’t Created',
				detail:
					'The prompt was closed or timed out before it finished. Try again, and follow your browser’s prompt to the end.'
			};
		}
		if (kind === 'InvalidStateError') {
			return {
				title: 'This Device Already Has One',
				detail:
					'This device or security key already holds a passkey for your account. Try again with another one.'
			};
		}
		return {
			title: 'Your Browser Couldn’t Create a Passkey',
			detail:
				'This device may have no fingerprint reader, face unlock or PIN set up. Set one up, or use a security key or your phone, and try again.'
		};
	}

	async function create() {
		step = 'create';
		problem = null;
		passwordError = null;
		try {
			const start = await postJson<{
				ceremony: string;
				options: never;
				message?: string;
				field?: string;
				reason?: string;
			}>('/profile/passkeys/options', { password });
			if (!start.ok) {
				const message = start.data.message ?? 'Could not start adding a passkey.';
				if (start.data.reason === 'sign-in-too-old' && againHref) {
					// A while since signing in: the provider must confirm it's them.
					problem = {
						title: 'Sign In Again to Continue',
						detail:
							'It’s been more than 5 minutes since you signed in. Sign in again with your identity provider, then add the passkey.',
						signInAgain: true
					};
				} else if (start.data.field === 'password') {
					// Back to the form, where the password is.
					passwordError = message;
					step = 'name';
				} else {
					problem = { title: 'Something Went Wrong', detail: message };
				}
				return;
			}
			const credential = await createPasskey(start.data.options);
			const finish = await postJson<{ recoveryCodes?: string[] | null; message?: string }>(
				'/profile/passkeys',
				{ ceremony: start.data.ceremony, name, credential }
			);
			if (!finish.ok) {
				problem = {
					title: 'The Passkey Wasn’t Saved',
					detail: finish.data.message ?? 'Could not add the passkey.'
				};
				return;
			}
			password = '';
			recoveryCodes = finish.data.recoveryCodes ?? [];
			step = 'done';
		} catch (error) {
			problem = browserProblem(error);
		}
	}

	function submitName(event: SubmitEvent) {
		event.preventDefault();
		void create();
	}
</script>

<PageTitle title="Set Up Your Passkey" />

<main
	class="relative isolate flex min-h-screen justify-center overflow-hidden bg-bg px-4 py-10"
	data-testid="passkey-setup"
>
	<GridBackdrop />
	<div class="flex w-full max-w-xl flex-col gap-6">
		<header class="flex flex-col items-center gap-3 text-center">
			<SignInMark />
			<h1 class="text-xl font-semibold text-fg">Set Up Your Passkey</h1>
			<ol class="flex flex-wrap justify-center gap-2 text-xs" aria-label="Passkey setup steps">
				{#each STEPS as s, i (s.key)}
					<li
						class="rounded-full px-2.5 py-1 {i === at
							? 'bg-accent text-accent-fg'
							: i < at
								? 'bg-success-soft text-success'
								: 'bg-surface-muted text-fg-muted'}"
						aria-current={i === at ? 'step' : undefined}
					>
						{i + 1}. {s.label}
					</li>
				{/each}
			</ol>
		</header>

		<section class="rounded-card border border-border bg-surface p-6 shadow-card">
			{#if step === 'welcome'}
				<h2 class="text-lg font-semibold text-fg">Welcome, {data.user.displayName}</h2>
				<div class="mt-2 flex flex-col gap-3 text-sm text-fg-muted">
					{#if data.user.passwordSession}
						<p>
							Signing in to {platformName()} with a password always needs a passkey too, so nobody can
							get in with your password alone.
						</p>
					{:else}
						<p>
							Your organization requires a second factor, and your single sign-on didn’t provide
							one. A passkey from this device fills the gap.
						</p>
					{/if}
					<p>
						A passkey is your fingerprint, face, device PIN or a security key. It takes a minute to
						set up, and then you can also sign in with it alone, with no password.
					</p>
				</div>
				{#if !data.passkeysEnabled}
					<p role="alert" class="mt-4 text-sm text-danger">
						Passkeys aren’t available: an administrator needs to set this server’s public URL.
					</p>
				{:else if !supported}
					<p role="alert" class="mt-4 text-sm text-danger">
						This browser doesn’t support passkeys. Sign in with a current version of Chrome, Edge,
						Firefox or Safari to continue.
					</p>
				{:else}
					<div class="mt-6 flex justify-end">
						<Button variant="primary" onclick={() => (step = 'name')}>Get Started</Button>
					</div>
				{/if}
			{:else if step === 'name'}
				<h2 class="text-lg font-semibold text-fg">Name Your Passkey</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					A name helps you tell your passkeys apart later, under your profile.
				</p>
				{#if signInAgainError(signedInAgain, data.user.ssoProviderName)}
					<p role="alert" class="mb-4 text-sm text-danger">
						{signInAgainError(signedInAgain, data.user.ssoProviderName)}
					</p>
				{:else if signedInAgain === '1'}
					<p role="status" class="mb-4 text-sm text-fg">
						You’re signed in again: create your passkey within 5 minutes.
					</p>
				{/if}
				<form class="flex flex-col gap-4" onsubmit={submitName}>
					<Field label="Passkey name" for="passkeyName" required>
						<Input id="passkeyName" name="name" bind:value={name} maxlength={100} required />
					</Field>
					{#if data.user.passwordSession || passwordError}
						<Field
							label="Your password"
							for="passkeyPassword"
							hint="To confirm it’s you."
							error={passwordError ?? undefined}
							required
						>
							<Input
								id="passkeyPassword"
								name="password"
								type="password"
								autocomplete="current-password"
								bind:value={password}
								invalid={!!passwordError}
								required
							/>
						</Field>
					{/if}
					<div class="flex justify-between">
						<Button variant="ghost" onclick={() => (step = 'welcome')}>Back</Button>
						<Button type="submit" variant="primary">Create Passkey</Button>
					</div>
				</form>
			{:else if step === 'create'}
				{#if problem}
					<div role="alert">
						<h2 class="text-lg font-semibold text-fg">{problem.title}</h2>
						<p class="mt-1 text-sm text-fg-muted">{problem.detail}</p>
					</div>
					<div class="mt-6 flex justify-between">
						<Button variant="ghost" onclick={() => (step = 'name')}>Back</Button>
						{#if problem.signInAgain && againHref}
							<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- a server route that redirects to the provider. -->
							<Button variant="primary" href={againHref} data-sveltekit-reload>
								Sign In Again
							</Button>
						{:else}
							<Button variant="primary" onclick={create}>Try Again</Button>
						{/if}
					</div>
				{:else}
					<h2 class="text-lg font-semibold text-fg">Waiting for Your Device…</h2>
					<p class="mt-1 text-sm text-fg-muted" aria-live="polite">
						Follow your browser’s prompt: touch your fingerprint reader, look at your camera, enter
						your device PIN, or insert your security key.
					</p>
				{/if}
			{:else}
				<h2 class="text-lg font-semibold text-fg">Your Passkey Is Ready</h2>
				<p class="mt-1 mb-4 text-sm text-fg-muted">
					{data.user.passwordSession
						? `From now on, ${platformName()} asks for it after your password. You can also sign in with it alone.`
						: `You can now use ${platformName()}. Next time, you can sign in with your passkey alone.`}
				</p>
				{#if recoveryCodes.length}
					<div
						class="mb-4 rounded-control border border-warning/40 bg-warning-soft p-4"
						data-testid="recovery-codes"
					>
						<p class="text-sm font-medium text-fg">Save your recovery codes</p>
						<p class="mt-1 text-sm text-fg-muted">
							Each one signs you in once if you lose your passkey. They’re shown only now: store
							them in your password manager.
						</p>
						<ul class="mt-3 grid grid-cols-2 gap-x-6 gap-y-1 font-mono text-sm text-fg">
							{#each recoveryCodes as code (code)}<li>{code}</li>{/each}
						</ul>
					</div>
				{/if}
				<p class="mb-4 text-sm text-fg-muted">
					Add a second passkey from your profile in case you lose this device.
				</p>
				<div class="flex justify-end">
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- `next` is a checked app path. -->
					<Button variant="primary" href={data.next}>Continue to {platformName()}</Button>
				</div>
			{/if}
		</section>

		<form method="POST" action="/logout" class="flex justify-center">
			<Button type="submit" variant="ghost" size="sm">Sign Out</Button>
		</form>
	</div>
</main>
