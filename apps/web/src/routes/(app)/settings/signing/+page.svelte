<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Badge, Button, Card, Field, Input, Switch, toast } from '@usehuxley/ui';
	import { day } from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let s = $derived(data.settings);
	let seal = $derived(s.seal);
	let replacing = $state(false);

	const said =
		(): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
			if (result.type === 'success') replacing = false;
		};
</script>

<PageTitle title="Signing · Settings" />

<div class="flex flex-col gap-6">
	<Card title="Signing" description="Defaults for new envelopes, and what signers agree to.">
		<form method="POST" action="?/save" class="grid gap-4 md:grid-cols-2" use:enhance={said()}>
			<Field label="Expire After (Days)" for="expiryDays">
				<Input
					id="expiryDays"
					name="expiryDays"
					type="number"
					min="1"
					max="365"
					value={s.expiryDays}
				/>
			</Field>
			<Field label="Remind Every (Days)" for="reminderDays" hint="Leave empty for no reminders.">
				<Input
					id="reminderDays"
					name="reminderDays"
					type="number"
					min="1"
					max="30"
					value={s.reminderDays ?? ''}
				/>
			</Field>
			<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
				<Switch name="requireCode" checked={s.requireCode} />
				Ask signers for an emailed code by default
			</label>
			<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
				<Switch name="quoteSignature" checked={s.quoteSignature} />
				Require a Signature to Accept Quotes
			</label>
			<p class="-mt-2 text-xs text-fg-muted md:col-span-2">
				Clients accept a quote in the portal by signing it as a document (with a certificate of
				completion), not by drawing a signature on the page.
			</p>
			<Field
				label="Timestamp Authority"
				for="tsaUrl"
				hint="An RFC 3161 server, for example http://timestamp.digicert.com. Seals are timestamped when set."
				class="md:col-span-2"
			>
				<Input id="tsaUrl" name="tsaUrl" type="url" value={s.tsaUrl ?? ''} placeholder="None" />
			</Field>
			<Field
				label="Consent"
				for="consentText"
				hint="What signers agree to before they sign. Leave empty for the wording below."
				class="md:col-span-2"
			>
				<textarea
					id="consentText"
					name="consentText"
					rows={3}
					maxlength={4000}
					class="rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg"
					placeholder={s.consent}>{s.consentText}</textarea
				>
			</Field>
			<div class="md:col-span-2">
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</form>
	</Card>

	<Card
		title="Sealing Certificate"
		description="Signed copies and certificates of completion are sealed with it, so changes show."
	>
		{#if seal}
			<dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1 text-sm">
				<dt class="text-fg-muted">Subject</dt>
				<dd class="text-fg">
					{seal.certificate.subject}
					<Badge tone={seal.source === 'generated' ? 'neutral' : 'success'}>
						{seal.source === 'generated' ? 'Made by Huxley' : 'Yours'}
					</Badge>
				</dd>
				<dt class="text-fg-muted">Issuer</dt>
				<dd class="text-fg">{seal.certificate.issuer}</dd>
				<dt class="text-fg-muted">Valid</dt>
				<dd class="text-fg">
					{day(seal.certificate.notBefore)} to {day(seal.certificate.notAfter)}
				</dd>
				<dt class="text-fg-muted">Key</dt>
				<dd class="text-fg">{seal.certificate.algorithm}</dd>
				<dt class="text-fg-muted">Fingerprint</dt>
				<dd class="font-mono text-xs break-all text-fg">{seal.certificate.fingerprint}</dd>
			</dl>
			{#if seal.certificate.selfSigned}
				<p class="mt-3 text-sm text-fg-muted">
					PDF readers don’t trust a self-signed certificate on their own, though they still show
					whether the document changed. Upload one from a certificate authority to have them trust
					it.
				</p>
			{/if}
		{:else}
			<p class="text-sm text-fg-muted">
				None yet: Huxley makes a self-signed one the first time it seals a document.
			</p>
		{/if}
		<div class="mt-4 flex flex-wrap gap-2">
			<Button onclick={() => (replacing = !replacing)}>Upload Certificate</Button>
			<form method="POST" action="?/generate" use:enhance={said()}>
				<Button type="submit" variant="ghost">Make a New Self-Signed Certificate</Button>
			</form>
		</div>
		{#if replacing}
			<form
				method="POST"
				action="?/upload"
				enctype="multipart/form-data"
				class="mt-4 flex flex-wrap items-end gap-3"
				use:enhance={said()}
			>
				<Field label="PKCS#12 File" for="p12">
					<input
						id="p12"
						name="file"
						type="file"
						accept=".p12,.pfx,application/x-pkcs12"
						required
						class="text-sm text-fg-muted"
					/>
				</Field>
				<Field label="Password" for="p12password">
					<Input id="p12password" name="password" type="password" autocomplete="off" />
				</Field>
				<Button type="submit" variant="primary">Use This Certificate</Button>
			</form>
		{/if}
	</Card>
</div>
