<!-- Request a Secret (sc-325): a link where a client sends a password or a
     file, encrypted in their browser to the request's own key. Huxley keeps
     only the link's hash, so it's shown once. Used from Secret Links, a
     ticket's reply box and the vault. -->
<script lang="ts">
	import { Copy } from '@lucide/svelte';
	import { Button, Dialog, Field, Input, Select, Switch, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import { expiryOptions } from './options.ts';

	type Settings = components['schemas']['SecretLinkSettings'];

	let {
		open = $bindable(false),
		settings,
		orgs = [],
		orgId = '',
		ticketId,
		vaultItem,
		contact,
		initialLabel = '',
		initialMessage = '',
		insertLabel,
		onCreated,
		onMade
	}: {
		open?: boolean;
		settings: Settings;
		/** Organizations to choose from, when `orgId` isn't fixed. */
		orgs?: { id: string; name: string }[];
		orgId?: string;
		ticketId?: string;
		/** The vault item the answer is for: saving it replaces the item's secret. */
		vaultItem?: { id: string; name: string };
		/** Offer "only this contact, signed in to the portal". */
		contact?: { id: string; name: string };
		initialLabel?: string;
		initialMessage?: string;
		/** With `onCreated`: the button that hands the link back (e.g. "Insert Link"). */
		insertLabel?: string;
		/** Gets the link. Without it, the link is shown to copy. */
		onCreated?: (url: string) => void;
		/** Told when a request is made, e.g. to refresh a list. */
		onMade?: () => void;
	} = $props();

	let chosenOrg = $state('');
	let label = $state('');
	let message = $state('');
	let hours = $state('24');
	let allowFile = $state(false);
	let contactOnly = $state(false);
	let busy = $state(false);
	let made: string | null = $state(null);
	let errors: Record<string, string> = $state({});

	let expiry = $derived(expiryOptions(settings));
	let org = $derived(orgId || chosenOrg);

	// Fresh each time it opens.
	$effect(() => {
		if (open) {
			label = initialLabel;
			message = initialMessage;
			hours = String(settings.defaultHours);
			allowFile = false;
			contactOnly = false;
			made = null;
			errors = {};
		}
	});

	async function create(e: SubmitEvent) {
		e.preventDefault();
		if (!org) {
			errors = { orgId: 'Choose who it’s for.' };
			return;
		}
		busy = true;
		try {
			const res = await fetch('/secret-links/requests', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					orgId: org,
					label: label.trim() || null,
					message: message.trim() || null,
					allowFile: settings.allowFiles && allowFile,
					expiresInHours: Number(hours),
					contactId: contactOnly && contact ? contact.id : null,
					ticketId: ticketId ?? null,
					vaultItemId: vaultItem?.id ?? null
				})
			});
			const body = (await res.json()) as {
				url?: string;
				message?: string;
				errors?: Record<string, string>;
			};
			if (!res.ok || !body.url) {
				errors = body.errors ?? {};
				toast.push({ title: body.message ?? 'Could not make the request.', tone: 'danger' });
				return;
			}
			onMade?.();
			if (onCreated) {
				onCreated(body.url);
				open = false;
				toast.push({ title: 'Secret request made.', tone: 'success' });
			} else {
				made = body.url;
			}
		} finally {
			busy = false;
		}
	}

	async function copy() {
		if (!made) return;
		await navigator.clipboard.writeText(made);
		toast.push({ title: 'Link copied.', tone: 'success' });
	}

	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<Dialog bind:open title="Request a Secret" size="wide">
	{#if made}
		<div class="flex flex-col gap-4">
			<p class="text-sm text-fg-muted">
				Send this link to the person. It’s shown only now. You’ll be told when they answer, and can
				see it under Secret Links.
			</p>
			<div class="flex items-center gap-2">
				<Input
					readonly
					value={made}
					aria-label="The request link"
					class="font-mono text-xs"
					data-testid="secret-request-url"
				/>
				<Button onclick={copy}><Copy size={16} /> Copy</Button>
			</div>
			<div class="flex justify-end">
				<Button variant="primary" onclick={() => (open = false)}>Done</Button>
			</div>
		</div>
	{:else}
		<form class="grid gap-4 md:grid-cols-2" onsubmit={create}>
			<p class="text-sm text-fg-muted md:col-span-2">
				The client opens the link in the portal and sends a password{settings.allowFiles
					? ' or a file'
					: ''}. It’s encrypted in their browser; you reveal it here, and can save it to the vault.
			</p>
			{#if !orgId}
				<Field label="For" for="sr-org" error={errors.orgId} class="md:col-span-2">
					<Select
						id="sr-org"
						bind:value={chosenOrg}
						placeholder="Choose an organization"
						options={orgs.map((o) => ({ value: o.id, label: o.name }))}
					/>
				</Field>
			{/if}
			{#if vaultItem}
				<p class="text-sm text-fg md:col-span-2">
					Saving the answer replaces the secret of <strong>{vaultItem.name}</strong>.
				</p>
			{/if}
			<Field
				label="Message"
				for="sr-message"
				error={errors.message}
				hint="Shown to them: what to send."
				class="md:col-span-2"
			>
				<textarea
					id="sr-message"
					bind:value={message}
					rows="2"
					maxlength={1000}
					placeholder="e.g. The new Wi-Fi password for the front office"
					class={textarea}></textarea>
			</Field>
			<Field label="Expires after" for="sr-hours" error={errors.expiresInHours}>
				<Select id="sr-hours" bind:value={hours} options={expiry} />
			</Field>
			<Field
				label="Label"
				for="sr-label"
				error={errors.label}
				hint="For you and your team; never shown to them."
			>
				<Input id="sr-label" bind:value={label} maxlength={200} />
			</Field>
			{#if settings.allowFiles}
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch bind:checked={allowFile} />
					They may send a file (at most {settings.maxFileKb} KiB)
				</label>
			{/if}
			{#if contact}
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch bind:checked={contactOnly} />
					Only {contact.name} can answer, signed in to the portal
				</label>
			{/if}
			<div class="flex justify-end gap-2 md:col-span-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary" disabled={busy}>
					{onCreated ? (insertLabel ?? 'Make Request') : 'Make Request'}
				</Button>
			</div>
		</form>
	{/if}
</Dialog>
