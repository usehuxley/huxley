<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { onMount, tick } from 'svelte';
	import { Copy, Download, KeyRound } from '@lucide/svelte';
	import { Button, Input } from '@usehuxley/ui';
	import { decryptSecret, looksLikeKey, type SecretPayload } from '@usehuxley/ui/secret-links';
	import type { SubmitFunction } from './$types';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let link = $derived(data.link);

	// The key is in the #fragment, which never leaves the browser. It's kept
	// for this tab while you sign in, then taken out of the address bar.
	let key: string | null = $state(null);
	let secret: SecretPayload | null = $state(null);
	let viewsLeft = $state(0);
	let message = $state('');
	let gone = $state(false);
	let busy = $state(false);
	let copied = $state(false);
	let fileUrl: string | null = $state(null);
	let opener: HTMLFormElement | undefined = $state();

	let store = $derived(`huxley-secret-link:${data.token}`);
	let needsSignIn = $derived(link.contactOnly && !link.signedInAsContact);
	let loginHref = $derived(
		`${resolve('/(auth)/login')}?next=${encodeURIComponent(resolve('/(auth)/s/[token]', { token: data.token }))}`
	);

	onMount(() => {
		const fromHash = decodeURIComponent(location.hash.slice(1));
		if (looksLikeKey(fromHash)) {
			key = fromHash;
			sessionStorage.setItem(store, fromHash);
			history.replaceState(history.state, '', location.pathname + location.search);
		} else {
			key = sessionStorage.getItem(store);
		}
		if (key && !needsSignIn && !link.retrievalStep && !link.needsPassphrase) {
			void tick().then(() => opener?.requestSubmit());
		}
		return () => {
			if (fileUrl) URL.revokeObjectURL(fileUrl);
		};
	});

	const opening: SubmitFunction = () => {
		busy = true;
		message = '';
		return async ({ result }) => {
			busy = false;
			if (result.type === 'success' && result.data && 'payload' in result.data) {
				try {
					secret = await decryptSecret(String(result.data.payload), key ?? '');
					viewsLeft = Number(result.data.viewsLeft ?? 0);
					sessionStorage.removeItem(store);
					if (secret.file) {
						fileUrl = URL.createObjectURL(
							new Blob([secret.file.data as BlobPart], { type: secret.file.type })
						);
					}
				} catch {
					message =
						'The link’s key doesn’t fit: check the whole link was copied, including the part after #.';
				}
			} else if (result.type === 'failure') {
				const back = result.data as { message?: string; gone?: boolean } | undefined;
				message = back?.message ?? 'That didn’t work. Try again.';
				gone = !!back?.gone;
			} else {
				message = 'That didn’t work. Try again.';
			}
		};
	};

	async function copy() {
		if (!secret?.text) return;
		await navigator.clipboard.writeText(secret.text);
		copied = true;
		setTimeout(() => (copied = false), 2000);
	}

	const box =
		'w-full rounded-control border border-border-strong bg-surface-sunken px-3 py-2 font-mono text-sm break-all whitespace-pre-wrap text-fg';
</script>

<svelte:head>
	<title>A Secret from {link.from}</title>
	<meta name="robots" content="noindex, nofollow" />
	<meta name="referrer" content="no-referrer" />
</svelte:head>

<main class="mx-auto flex min-h-[70vh] w-full max-w-xl flex-col justify-center gap-5 px-4 py-10">
	<div class="flex items-center gap-3">
		<span class="grid size-10 place-items-center rounded-full bg-accent text-accent-fg">
			<KeyRound size={20} aria-hidden="true" />
		</span>
		<div>
			<h1 class="text-xl font-bold text-fg">A Secret from {link.from}</h1>
			<p class="text-sm text-fg-muted">
				{#if secret}
					{viewsLeft === 0
						? 'This link is now used up, and the secret is deleted.'
						: `This link can be opened ${viewsLeft} more ${viewsLeft === 1 ? 'time' : 'times'}.`}
				{:else}
					It can be shown {link.viewsLeft === 1 ? 'once' : `${link.viewsLeft} more times`}, until
					{new Date(link.expiresAt).toLocaleString()}.
				{/if}
			</p>
		</div>
	</div>

	{#if secret}
		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			{#if secret.text}
				<pre class={box} data-testid="secret-text">{secret.text}</pre>
				<div class="flex gap-2">
					<Button variant="primary" onclick={copy}>
						<Copy size={16} />
						{copied ? 'Copied' : 'Copy'}
					</Button>
				</div>
			{/if}
			{#if secret.file && fileUrl}
				<a
					href={fileUrl}
					download={secret.file.name}
					class="inline-flex items-center gap-2 text-sm font-semibold text-accent hover:underline"
				>
					<Download size={16} /> Download {secret.file.name}
				</a>
			{/if}
			<p class="text-xs text-fg-muted">
				Save it somewhere safe now, like a password manager: once you leave, it can’t be shown
				again.
			</p>
		</section>
	{:else if !key}
		<p class="rounded-card border border-border bg-surface p-5 text-sm text-fg">
			This link is missing its key, the part after #. Open the whole link from the message it came
			in, or ask the sender for a new one.
		</p>
	{:else if needsSignIn}
		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<p class="text-sm text-fg">
				{link.signedIn
					? 'This link is for someone else. Sign in to the portal as the person it was sent to.'
					: 'Sign in to the portal to open this link.'}
			</p>
			{#if link.signedIn}
				<form method="POST" action={resolve('/logout')}>
					<Button type="submit">Sign Out</Button>
				</form>
				<p class="text-xs text-fg-muted">Then open the link again and sign in as them.</p>
			{:else}
				<div>
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- resolved, with ?next -->
					<Button variant="primary" href={loginHref}>Sign In</Button>
				</div>
			{/if}
		</section>
	{:else if gone}
		<p class="rounded-card border border-border bg-surface p-5 text-sm text-fg">{message}</p>
	{:else}
		<form
			method="POST"
			action="?/open"
			bind:this={opener}
			use:enhance={opening}
			class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5"
		>
			{#if link.needsPassphrase}
				<label for="passphrase" class="text-sm font-medium text-fg">Passphrase</label>
				<Input
					id="passphrase"
					name="passphrase"
					type="password"
					autocomplete="off"
					required
					placeholder="The sender gave you this separately"
				/>
			{/if}
			{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
			<div>
				<Button type="submit" variant="primary" disabled={busy}>Show the Secret</Button>
			</div>
			<p class="text-xs text-fg-muted">
				Showing it uses up a view. Huxley can’t read it: it’s decrypted here, in your browser.
			</p>
		</form>
	{/if}
</main>
