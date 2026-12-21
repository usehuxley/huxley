<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let sha256 = $state('');
	let name = $state('');
	let hashing = $state(false);
	let formEl: HTMLFormElement | undefined = $state();

	async function choose(e: Event & { currentTarget: HTMLInputElement }) {
		const file = e.currentTarget.files?.[0];
		if (!file) return;
		hashing = true;
		name = file.name;
		const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer());
		sha256 = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
		hashing = false;
		await Promise.resolve();
		formEl?.requestSubmit();
	}

	const when = (s: string | null | undefined) => (s ? new Date(s).toLocaleString() : '');
</script>

<svelte:head>
	<title>Verify a Signed Document · {data.branding.name}</title>
</svelte:head>

<main class="flex min-h-screen items-start justify-center bg-bg px-4 py-10">
	<div class="w-full max-w-lg rounded-card border border-border bg-surface p-6 shadow-card">
		<h1 class="text-xl font-semibold text-fg">Verify a Signed Document</h1>
		<p class="mt-1 text-sm text-fg-muted">
			Check that a signed PDF from {data.branding.name} hasn’t changed since it was signed. The file stays
			on your device: only its fingerprint (SHA-256) is checked.
		</p>
		<form method="POST" class="mt-4 flex flex-col gap-3" use:enhance bind:this={formEl}>
			<label class="flex flex-col gap-1 text-sm text-fg">
				Signed PDF
				<input
					type="file"
					accept="application/pdf,.pdf"
					onchange={choose}
					class="text-sm text-fg-muted"
				/>
			</label>
			<input type="hidden" name="sha256" value={sha256} />
			<input type="hidden" name="name" value={name} />
			<div>
				<Button type="submit" variant="primary" disabled={!sha256 || hashing}>
					{hashing ? 'Checking…' : 'Check'}
				</Button>
			</div>
		</form>
		{#if form && 'message' in form && form.message}
			<p class="mt-3 text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		{#if form && 'result' in form && form.result}
			{@const r = form.result}
			{#if r.found}
				<section class="mt-5 rounded-card bg-success-soft p-4" role="status">
					<h2 class="font-medium text-fg">Verified</h2>
					<p class="mt-1 text-sm text-fg">
						{form.name || 'This file'} is the {r.document === 'certificate'
							? 'certificate of completion'
							: 'signed copy'} of “{r.title}”, unchanged.
					</p>
					<dl class="mt-3 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
						<dt class="text-fg-muted">Completed</dt>
						<dd class="text-fg">{when(r.completedAt)}</dd>
						{#each r.signers as s, i (i)}
							<dt class="text-fg-muted">Signed by</dt>
							<dd class="text-fg">{s.name}{s.signedAt ? `, ${when(s.signedAt)}` : ''}</dd>
						{/each}
						<dt class="text-fg-muted">Envelope</dt>
						<dd class="font-mono text-xs break-all text-fg">{r.envelopeId}</dd>
					</dl>
				</section>
			{:else}
				<section class="mt-5 rounded-card bg-danger-soft p-4" role="status">
					<h2 class="font-medium text-fg">Not Found</h2>
					<p class="mt-1 text-sm text-fg">
						This file doesn’t match any document signed here. If it was signed here, it has been
						changed since: ask the sender for the original.
					</p>
				</section>
			{/if}
		{/if}
	</div>
</main>
