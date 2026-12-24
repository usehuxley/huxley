<script lang="ts">
	import { enhance } from '#lib/enhance.ts';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { onMount } from 'svelte';
	import { Button, Field, Input } from '@usehuxley/ui';
	import { isCancelled, passkeysSupported, postJson, usePasskey } from '#lib/passkey.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let supported = $state(false);
	let waiting = $state(false);
	let passkeyError = $state<string | null>(null);

	let hasPasskey = $derived(data.methods.includes('passkey'));
	let hasCode = $derived(
		data.methods.length === 0 ||
			data.methods.includes('totp') ||
			data.methods.includes('recoveryCode')
	);

	onMount(() => {
		supported = passkeysSupported();
	});

	async function signInWithPasskey() {
		waiting = true;
		passkeyError = null;
		try {
			const start = await postJson<{ ceremony: string; options: never; message?: string }>(
				'/auth/code/passkey/options'
			);
			if (!start.ok) {
				passkeyError = start.data.message ?? 'Sign-in timed out. Start again.';
				return;
			}
			const credential = await usePasskey(start.data.options);
			const done = await postJson<{ message?: string }>('/auth/code/passkey', {
				ceremony: start.data.ceremony,
				credential
			});
			if (!done.ok) {
				passkeyError = done.data.message ?? 'That passkey didn’t work.';
				return;
			}
			// eslint-disable-next-line svelte/no-navigation-without-resolve -- `next` is a checked local path
			await goto(data.next, { invalidateAll: true });
		} catch (error) {
			if (!isCancelled(error)) passkeyError = 'Your browser couldn’t use a passkey.';
		} finally {
			waiting = false;
		}
	}
</script>

<svelte:head>
	<title>Sign in · {data.branding.name}</title>
</svelte:head>

<main class="flex min-h-screen items-center justify-center bg-bg px-4">
	<div class="w-full max-w-sm rounded-card border border-border bg-surface p-6 shadow-card">
		<h1 class="text-xl font-semibold text-fg">Confirm It’s You</h1>
		{#if hasPasskey && supported}
			<Button variant="primary" block class="mt-5" disabled={waiting} onclick={signInWithPasskey}>
				{waiting ? 'Waiting for Your Device…' : 'Use a Passkey'}
			</Button>
			{#if passkeyError}
				<p class="mt-3 text-sm text-danger" role="alert">{passkeyError}</p>
			{/if}
		{/if}
		{#if hasCode}
			<p class="mt-5 text-sm text-fg-muted">
				{data.methods.includes('totp')
					? 'Enter the code from your authenticator app, or one of your recovery codes.'
					: 'Or enter one of your recovery codes.'}
			</p>
			<form method="POST" class="mt-3 flex flex-col gap-4" use:enhance>
				<input type="hidden" name="next" value={data.next} />
				<Field label="Code" for="code">
					<Input id="code" name="code" autocomplete="one-time-code" inputmode="text" required />
				</Field>
				<Button type="submit" variant={hasPasskey && supported ? 'secondary' : 'primary'} block>
					Sign In
				</Button>
			</form>
		{/if}
		{#if form?.message}<p class="mt-3 text-sm text-danger" role="alert">{form.message}</p>{/if}
		<p class="mt-5 text-center text-sm">
			<a href={resolve('/(auth)/login')} class="text-accent hover:underline">Start Again</a>
		</p>
	</div>
</main>
