<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { Button, Dialog, Input, PdfPages } from '@usehuxley/ui';
	import SignaturePad from '#lib/signing/SignaturePad.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let view = $derived(data.view);
	let token = $derived(page.params.token ?? '');
	let documentUrl = $derived(resolve('/(auth)/sign/[token]/document', { token }));
	let finalUrl = $derived(resolve('/(auth)/sign/[token]/final', { token }));

	let signature: string | null = $state(null);
	let signatureKind: 'drawn' | 'typed' = $state('drawn');
	let initials: string | null = $state(null);
	let values: Record<string, string> = $state({});
	let adopting: 'signature' | 'initials' | null = $state(null);
	let declineOpen = $state(false);
	let busy = $state(false);
	let declined = $derived(form && 'done' in form && form.done === 'declined');
	let codeSent = $derived(
		!!form &&
			(('done' in form && form.done === 'code-sent') || ('codeSent' in form && !!form.codeSent))
	);

	let mine = $derived(view.fields.filter((f) => f.mine));
	let missing = $derived(
		mine.filter((f) => {
			if (!f.required) return false;
			if (f.kind === 'signature') return !signature;
			if (f.kind === 'initials') return !initials;
			if (f.kind === 'text') return !(values[f.id] ?? '').trim();
			if (f.kind === 'checkbox') return values[f.id] !== 'true';
			return false;
		})
	);
	let payload = $derived(
		JSON.stringify({
			values: mine
				.filter((f) => f.kind === 'text' || f.kind === 'checkbox' || f.kind === 'name')
				.map((f) => ({ fieldId: f.id, value: values[f.id] ?? '' })),
			signature: mine.some((f) => f.kind === 'signature') ? signature : null,
			signatureKind,
			initials: mine.some((f) => f.kind === 'initials') ? initials : null
		})
	);
	const today = new Date().toLocaleDateString(undefined, {
		year: 'numeric',
		month: 'long',
		day: 'numeric'
	});

	function adopt(png: string, kind: 'drawn' | 'typed') {
		if (adopting === 'signature') {
			signature = png;
			signatureKind = kind;
		} else {
			initials = png;
		}
		adopting = null;
	}

	const working = () => {
		busy = true;
		return async ({ update }: { update: (o?: { invalidateAll?: boolean }) => Promise<void> }) => {
			await update();
			busy = false;
		};
	};
</script>

<svelte:head>
	<title>Sign: {view.title}</title>
	<meta name="robots" content="noindex" />
	<meta name="referrer" content="no-referrer" />
</svelte:head>

<main class="mx-auto flex min-h-screen w-full max-w-4xl flex-col gap-4 px-4 py-8">
	<header class="rounded-card border border-border bg-surface p-5 shadow-card">
		<h1 class="text-xl font-semibold text-fg">{view.title}</h1>
		<p class="mt-1 text-sm text-fg-muted">
			From {view.sender} · {view.orgName}{#if view.expiresAt}
				· Sign by {new Date(view.expiresAt).toLocaleDateString()}{/if}
		</p>
		{#if view.message}<p class="mt-3 whitespace-pre-line text-fg">{view.message}</p>{/if}
	</header>

	{#if form && 'message' in form && form.message}
		<p class="rounded-card bg-danger-soft px-4 py-3 text-sm text-danger" role="alert">
			{form.message}
		</p>
	{/if}

	{#if declined}
		<section class="rounded-card border border-border bg-surface p-5" role="status">
			<h2 class="font-medium text-fg">You Declined to Sign</h2>
			<p class="mt-1 text-sm text-fg-muted">
				We’ve let {view.sender} know. You can close this page.
			</p>
		</section>
	{:else if view.needsCode}
		<section class="rounded-card border border-border bg-surface p-5">
			<h2 class="font-medium text-fg">Confirm It’s You</h2>
			<p class="mt-1 text-sm text-fg-muted">
				We’ll email a six-digit code to {view.maskedEmail}.
			</p>
			{#if codeSent}
				<form
					method="POST"
					action="?/verifyCode"
					class="mt-4 flex flex-wrap items-end gap-2"
					use:enhance={working}
				>
					<label class="flex flex-col gap-1 text-sm text-fg">
						Code
						<Input
							name="code"
							inputmode="numeric"
							autocomplete="one-time-code"
							maxlength={6}
							required
						/>
					</label>
					<Button type="submit" variant="primary" disabled={busy}>Verify</Button>
				</form>
				<form method="POST" action="?/sendCode" class="mt-2" use:enhance={working}>
					<Button type="submit" variant="ghost" size="sm" disabled={busy}>Send Another Code</Button>
				</form>
			{:else}
				<form method="POST" action="?/sendCode" class="mt-4" use:enhance={working}>
					<Button type="submit" variant="primary" disabled={busy}>Email Me a Code</Button>
				</form>
			{/if}
		</section>
	{:else}
		{#if view.recipientStatus === 'signed'}
			<section class="rounded-card border border-border bg-success-soft p-5" role="status">
				<h2 class="font-medium text-fg">
					{view.status === 'completed' ? 'Everyone Has Signed' : 'You’ve Signed'}
				</h2>
				<p class="mt-1 text-sm text-fg-muted">
					{#if view.finalAvailable}
						The signed copy is ready, with its certificate of completion.
					{:else if view.status === 'completed'}
						We’re sealing the signed copy. We’ll email it to you shortly.
					{:else}
						We’ll email you the signed copy once everyone has signed.
					{/if}
				</p>
				{#if view.finalAvailable}
					<a
						class="mt-3 inline-block font-medium text-accent hover:underline"
						href={finalUrl}
						data-sveltekit-reload
					>
						Download the Signed Copy
					</a>
				{/if}
			</section>
		{:else if !view.canSign}
			<section class="rounded-card border border-border bg-surface p-5" role="status">
				<h2 class="font-medium text-fg">It’s Not Your Turn Yet</h2>
				<p class="mt-1 text-sm text-fg-muted">
					We’ll email you when it’s ready for your signature.
				</p>
			</section>
		{:else if !view.consented}
			<section class="rounded-card border border-border bg-surface p-5">
				<h2 class="font-medium text-fg">Electronic Records and Signatures</h2>
				<p class="mt-2 text-sm whitespace-pre-line text-fg">{view.consent}</p>
				<form method="POST" action="?/consent" class="mt-4 flex gap-2" use:enhance={working}>
					<Button type="submit" variant="primary" disabled={busy}>I Agree</Button>
					<Button variant="secondary" onclick={() => (declineOpen = true)}>Decline to Sign</Button>
				</form>
			</section>
		{/if}

		<div class="flex flex-wrap items-center justify-between gap-2">
			<p class="text-sm text-fg-muted">{view.documentName}</p>
			<a
				class="text-sm font-medium text-accent hover:underline"
				href="{documentUrl}?download"
				data-sveltekit-reload
			>
				Download
			</a>
		</div>

		{#if token}
			<PdfPages src={documentUrl} label={view.documentName}>
				{#snippet overlay(index)}
					{#each view.fields.filter((f) => f.page === index + 1) as f (f.id)}
						<div
							class="absolute flex items-center justify-center overflow-hidden rounded-sm text-xs"
							class:field-mine={f.mine && view.canSign && view.consented}
							class:field-other={!f.mine}
							style:left="{f.x * 100}%"
							style:top="{f.y * 100}%"
							style:width="{f.width * 100}%"
							style:height="{f.height * 100}%"
						>
							{#if f.mine && view.canSign && view.consented}
								{#if f.kind === 'signature' || f.kind === 'initials'}
									{@const png = f.kind === 'signature' ? signature : initials}
									<button
										type="button"
										class="flex h-full w-full items-center justify-center"
										onclick={() => (adopting = f.kind === 'signature' ? 'signature' : 'initials')}
									>
										{#if png}
											<img src={png} alt="Your {f.kind}" class="h-full w-full object-contain" />
										{:else}
											<span class="font-medium text-accent">
												{f.kind === 'signature' ? 'Sign Here' : 'Initial Here'}
											</span>
										{/if}
									</button>
								{:else if f.kind === 'date'}
									<span class="text-fg">{today}</span>
								{:else if f.kind === 'name'}
									<span class="text-fg">{view.name}</span>
								{:else if f.kind === 'text'}
									<input
										class="h-full w-full bg-transparent px-1 text-fg outline-none"
										placeholder={f.label || 'Text'}
										aria-label={f.label || 'Text'}
										maxlength={500}
										bind:value={values[f.id]}
									/>
								{:else if f.kind === 'checkbox'}
									<input
										type="checkbox"
										class="h-4 w-4"
										aria-label={f.label || 'Check'}
										checked={values[f.id] === 'true'}
										onchange={(e) => (values[f.id] = e.currentTarget.checked ? 'true' : 'false')}
									/>
								{/if}
							{:else if f.filled}
								<span class="truncate px-1 text-fg-muted">{f.value ?? '✓'}</span>
							{/if}
						</div>
					{/each}
				{/snippet}
			</PdfPages>
		{/if}

		{#if view.canSign && view.consented}
			<div
				class="sticky bottom-0 flex flex-wrap items-center justify-between gap-3 rounded-card border border-border bg-surface p-4 shadow-card"
			>
				<p class="text-sm text-fg-muted" role="status">
					{missing.length === 0
						? 'Ready to sign.'
						: `${missing.length} required ${missing.length === 1 ? 'field' : 'fields'} left.`}
				</p>
				<div class="flex gap-2">
					<Button variant="secondary" onclick={() => (declineOpen = true)}>Decline to Sign</Button>
					<form method="POST" action="?/sign" use:enhance={working}>
						<input type="hidden" name="payload" value={payload} />
						<Button type="submit" variant="primary" disabled={busy || missing.length > 0}>
							Finish
						</Button>
					</form>
				</div>
			</div>
		{/if}
	{/if}
</main>

<Dialog
	bind:open={() => adopting !== null, (v) => (adopting = v ? adopting : null)}
	title={adopting === 'initials' ? 'Adopt Your Initials' : 'Adopt Your Signature'}
>
	{#if adopting}
		<SignaturePad
			name={view.name}
			initials={adopting === 'initials'}
			onadopt={adopt}
			oncancel={() => (adopting = null)}
		/>
	{/if}
</Dialog>

<Dialog bind:open={declineOpen} title="Decline to Sign">
	<form
		method="POST"
		action="?/decline"
		class="flex flex-col gap-3"
		use:enhance={() => {
			busy = true;
			return async ({ update }) => {
				await update({ invalidateAll: false });
				busy = false;
				declineOpen = false;
			};
		}}
	>
		<p class="text-sm text-fg-muted">
			{view.sender} will see your reason. The document won’t be signed by anyone else.
		</p>
		<label class="flex flex-col gap-1 text-sm text-fg">
			Reason
			<textarea
				name="reason"
				required
				maxlength={1000}
				rows={3}
				class="rounded-control border border-border bg-surface px-3 py-2 text-fg"></textarea>
		</label>
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (declineOpen = false)}>Cancel</Button>
			<Button type="submit" variant="danger" disabled={busy}>Decline</Button>
		</div>
	</form>
</Dialog>

<style>
	.field-mine {
		background: color-mix(in srgb, var(--color-accent) 14%, transparent);
		outline: 2px solid var(--color-accent);
	}
	.field-other {
		outline: 1px dashed var(--color-border-strong);
	}
</style>
