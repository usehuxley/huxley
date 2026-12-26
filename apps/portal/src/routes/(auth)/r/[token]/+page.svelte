<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { CircleCheck, LockKeyhole } from '@lucide/svelte';
	import { Button } from '@usehuxley/ui';
	import { encryptForRequest, type SecretPayload } from '@usehuxley/ui/secret-links';
	import type { PageProps, SubmitFunction } from './$types';

	let { data }: PageProps = $props();
	let request = $derived(data.request);

	let text = $state('');
	let file: File | null = $state(null);
	let message = $state('');
	let gone = $state(false);
	let sent = $state(false);
	let busy = $state(false);

	let needsSignIn = $derived(request.contactOnly && !request.signedInAsContact);
	let loginHref = $derived(
		`${resolve('/(auth)/login')}?next=${encodeURIComponent(resolve('/(auth)/r/[token]', { token: data.token }))}`
	);

	function pickFile(e: Event) {
		const input = e.currentTarget as HTMLInputElement;
		const picked = input.files?.[0] ?? null;
		if (picked && picked.size > request.maxFileKb * 1024) {
			message = `The file can be at most ${request.maxFileKb} KiB.`;
			input.value = '';
			file = null;
			return;
		}
		message = '';
		file = picked;
	}

	// The answer is encrypted here, to the request's key, before it's sent:
	// only what's encrypted goes in the form.
	const sending: SubmitFunction = async ({ formData, cancel }) => {
		if (!text.trim() && !file) {
			message = request.allowFile ? 'Type the secret, or choose a file.' : 'Type the secret.';
			cancel();
			return;
		}
		busy = true;
		message = '';
		const secret: SecretPayload = {
			...(text ? { text } : {}),
			...(file
				? {
						file: {
							name: file.name,
							type: file.type || 'application/octet-stream',
							data: new Uint8Array(await file.arrayBuffer())
						}
					}
				: {})
		};
		const { ephemeralKey, payload } = await encryptForRequest(request.publicKey, secret);
		formData.set('ephemeralKey', ephemeralKey);
		formData.set('payload', payload);
		formData.set('hasFile', String(file !== null));
		return ({ result }) => {
			busy = false;
			if (result.type === 'success') {
				sent = true;
				text = '';
				file = null;
			} else if (result.type === 'failure') {
				const back = result.data as { message?: string; gone?: boolean } | undefined;
				message = back?.message ?? 'That didn’t work. Try again.';
				gone = !!back?.gone;
			} else {
				message = 'That didn’t work. Try again.';
			}
		};
	};

	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg';
</script>

<svelte:head>
	<title>{request.from} Asks for a Secret</title>
	<meta name="robots" content="noindex, nofollow" />
	<meta name="referrer" content="no-referrer" />
</svelte:head>

<main class="mx-auto flex min-h-[70vh] w-full max-w-xl flex-col justify-center gap-5 px-4 py-10">
	<div class="flex items-center gap-3">
		<span class="grid size-10 place-items-center rounded-full bg-accent text-accent-fg">
			<LockKeyhole size={20} aria-hidden="true" />
		</span>
		<div>
			<h1 class="text-xl font-bold text-fg">{request.from} Asks for a Secret</h1>
			<p class="text-sm text-fg-muted">
				{#if sent}
					Sent. This link is now used up.
				{:else}
					You can answer once, until {new Date(request.expiresAt).toLocaleString()}.
				{/if}
			</p>
		</div>
	</div>

	{#if sent}
		<section
			class="flex items-start gap-3 rounded-card border border-border bg-surface p-5 text-sm text-fg"
			data-testid="secret-request-sent"
		>
			<CircleCheck size={18} class="mt-0.5 shrink-0 text-success" aria-hidden="true" />
			<p>
				Thanks: {request.from} has it. It was encrypted in your browser, so only they can read it.
			</p>
		</section>
	{:else if needsSignIn}
		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<p class="text-sm text-fg">
				{request.signedIn
					? 'This request is for someone else. Sign in to the portal as the person it was sent to.'
					: 'Sign in to the portal to answer this request.'}
			</p>
			{#if request.signedIn}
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
			action="?/send"
			use:enhance={sending}
			class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5"
		>
			{#if request.message}
				<p class="text-sm whitespace-pre-wrap text-fg" data-testid="secret-request-message">
					{request.message}
				</p>
			{/if}
			<label for="secret" class="text-sm font-medium text-fg">Secret</label>
			<!-- Never in the form itself: only the encrypted copy is sent. -->
			<textarea
				id="secret"
				bind:value={text}
				rows="3"
				maxlength={20000}
				autocomplete="off"
				spellcheck="false"
				class={box}></textarea>
			{#if request.allowFile}
				<label for="secret-file" class="text-sm font-medium text-fg">
					Or a File <span class="font-normal text-fg-muted">(at most {request.maxFileKb} KiB)</span>
				</label>
				<input id="secret-file" type="file" class="text-sm text-fg" onchange={pickFile} />
			{/if}
			{#if message}<p class="text-sm text-danger" role="alert">{message}</p>{/if}
			<div>
				<Button type="submit" variant="primary" disabled={busy}>Send Securely</Button>
			</div>
			<p class="text-xs text-fg-muted">
				It’s encrypted here, in your browser, so only {request.from} can read it. You can send it once.
			</p>
		</form>
	{/if}
</main>
