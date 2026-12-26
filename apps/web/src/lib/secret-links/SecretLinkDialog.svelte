<!-- New Secret Link (sc-319, ADR-148): the secret is encrypted here, in the
     browser, with a key that only goes in the link's #fragment. Huxley gets
     the ciphertext and the options, never the key, so the link is shown
     once. Used from Secret Links, a ticket's reply box and the vault. -->
<script lang="ts">
	import { Copy, Dices } from '@lucide/svelte';
	import { Button, Dialog, Field, Input, Select, Switch, toast } from '@usehuxley/ui';
	import { encryptSecret } from '@usehuxley/ui/secret-links';
	import type { components } from '@usehuxley/api-client';
	import { expiryOptions, generatePassword } from './options.ts';

	type Settings = components['schemas']['SecretLinkSettings'];

	let {
		open = $bindable(false),
		settings,
		orgs = [],
		orgId = '',
		ticketId,
		vaultItemId,
		contact,
		initialText = '',
		initialLabel = '',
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
		vaultItemId?: string;
		/** Offer "only this contact, signed in to the portal". */
		contact?: { id: string; name: string };
		initialText?: string;
		initialLabel?: string;
		/** With `onCreated`: the button that hands the link back (e.g. "Insert Link"). */
		insertLabel?: string;
		/** Gets the link (with its key). Without it, the link is shown to copy. */
		onCreated?: (url: string) => void;
		/** Told when a link is made (without its key), e.g. to refresh a list. */
		onMade?: () => void;
	} = $props();

	let chosenOrg = $state('');
	let text = $state('');
	let label = $state('');
	let views = $state('1');
	let hours = $state('24');
	let passphrase = $state('');
	let contactOnly = $state(false);
	let retrieval = $state(true);
	let file: File | null = $state(null);
	let busy = $state(false);
	let made: string | null = $state(null);
	let errors: Record<string, string> = $state({});

	let expiry = $derived(expiryOptions(settings));
	let org = $derived(orgId || chosenOrg);

	// Fresh each time it opens.
	$effect(() => {
		if (open) {
			text = initialText;
			label = initialLabel;
			views = String(settings.defaultViews);
			hours = String(settings.defaultHours);
			passphrase = '';
			contactOnly = false;
			retrieval = settings.retrievalStep;
			file = null;
			made = null;
			errors = {};
		}
	});

	function pickFile(e: Event) {
		const input = e.currentTarget as HTMLInputElement;
		const picked = input.files?.[0] ?? null;
		if (picked && picked.size > settings.maxFileKb * 1024) {
			errors = { ...errors, file: `At most ${settings.maxFileKb} KiB.` };
			input.value = '';
			file = null;
			return;
		}
		errors = { ...errors, file: '' };
		file = picked;
	}

	async function create(e: SubmitEvent) {
		e.preventDefault();
		if (!org) {
			errors = { orgId: 'Choose who it’s for.' };
			return;
		}
		if (!text.trim() && !file) {
			errors = { text: 'Type the secret, or choose a file.' };
			return;
		}
		busy = true;
		try {
			const { payload, key } = await encryptSecret({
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
			});
			const res = await fetch('/secret-links/create', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					orgId: org,
					payload,
					hasFile: file !== null,
					label: label.trim() || null,
					views: Number(views),
					expiresInHours: Number(hours),
					passphrase: passphrase || null,
					contactId: contactOnly && contact ? contact.id : null,
					retrievalStep: retrieval,
					ticketId: ticketId ?? null,
					vaultItemId: vaultItemId ?? null
				})
			});
			const body = (await res.json()) as {
				url?: string;
				message?: string;
				errors?: Record<string, string>;
			};
			if (!res.ok || !body.url) {
				errors = body.errors ?? {};
				toast.push({ title: body.message ?? 'Could not make the link.', tone: 'danger' });
				return;
			}
			const url = `${body.url}#${key}`;
			text = '';
			onMade?.();
			if (onCreated) {
				onCreated(url);
				open = false;
				toast.push({ title: 'Secret link made.', tone: 'success' });
			} else {
				made = url;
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
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg';
</script>

<Dialog bind:open title="New Secret Link" size="wide">
	{#if made}
		<div class="flex flex-col gap-4">
			<p class="text-sm text-fg-muted">
				Send this link to the person. It’s shown only now: Huxley doesn’t keep its key, so it can’t
				show it again.
			</p>
			<div class="flex items-center gap-2">
				<Input
					readonly
					value={made}
					aria-label="The secret link"
					class="font-mono text-xs"
					data-testid="secret-link-url"
				/>
				<Button onclick={copy}><Copy size={16} /> Copy</Button>
			</div>
			<div class="flex justify-end">
				<Button variant="primary" onclick={() => (open = false)}>Done</Button>
			</div>
		</div>
	{:else}
		<form class="grid gap-4 md:grid-cols-2" onsubmit={create}>
			{#if !orgId}
				<Field label="For" for="sl-org" error={errors.orgId} class="md:col-span-2">
					<Select
						id="sl-org"
						bind:value={chosenOrg}
						placeholder="Choose an organization"
						options={orgs.map((o) => ({ value: o.id, label: o.name }))}
					/>
				</Field>
			{/if}
			<Field
				label="Secret"
				for="sl-text"
				error={errors.text}
				hint="Encrypted in your browser before it’s sent."
				class="md:col-span-2"
			>
				<textarea
					id="sl-text"
					bind:value={text}
					rows="3"
					maxlength={20000}
					autocomplete="off"
					spellcheck="false"
					class={textarea}></textarea>
			</Field>
			<div class="-mt-2 md:col-span-2">
				<Button size="sm" onclick={() => (text = generatePassword())}>
					<Dices size={14} /> Generate a Password
				</Button>
			</div>
			{#if settings.allowFiles}
				<Field
					label="File"
					for="sl-file"
					error={errors.file}
					hint="Optional, at most {settings.maxFileKb} KiB."
					class="md:col-span-2"
				>
					<input id="sl-file" type="file" class="text-sm text-fg" onchange={pickFile} />
				</Field>
			{/if}
			<Field label="Views" for="sl-views" error={errors.views}>
				<Input
					id="sl-views"
					type="number"
					min="1"
					max={settings.maxViews}
					bind:value={views}
					required
				/>
			</Field>
			<Field label="Expires after" for="sl-hours" error={errors.expiresInHours}>
				<Select id="sl-hours" bind:value={hours} options={expiry} />
			</Field>
			<Field
				label="Passphrase"
				for="sl-passphrase"
				error={errors.passphrase}
				hint="Optional. Tell it to them another way, e.g. by phone."
			>
				<Input id="sl-passphrase" bind:value={passphrase} autocomplete="off" />
			</Field>
			<Field
				label="Label"
				for="sl-label"
				error={errors.label}
				hint="For you and your team; never shown on the link."
			>
				<Input id="sl-label" bind:value={label} maxlength={200} />
			</Field>
			<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
				<Switch bind:checked={retrieval} />
				Ask for a click before showing it, so email link checkers don’t use up a view
			</label>
			{#if contact}
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch bind:checked={contactOnly} />
					Only {contact.name} can open it, signed in to the portal
				</label>
			{/if}
			<div class="flex justify-end gap-2 md:col-span-2">
				<Button onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary" disabled={busy}>
					{onCreated ? (insertLabel ?? 'Make Link') : 'Make Link'}
				</Button>
			</div>
		</form>
	{/if}
</Dialog>
