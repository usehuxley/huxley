<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import {
		Copy,
		Download,
		Eye,
		EyeOff,
		KeyRound,
		LockKeyhole,
		Paperclip,
		Plus,
		Send
	} from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		toast
	} from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	import SecretLinkDialog from '#lib/secret-links/SecretLinkDialog.svelte';
	import SecretRequestDialog from '#lib/secret-links/SecretRequestDialog.svelte';

	type Item = components['schemas']['VaultItem'];
	let {
		items,
		canManage,
		orgId = '',
		secretLinks = null
	}: {
		items: Item[];
		canManage: boolean;
		orgId?: string;
		/** Secret link settings, when you may send items as secret links (sc-319). */
		secretLinks?: components['schemas']['SecretLinkSettings'] | null;
	} = $props();

	// Sending an item as a secret link: revealed (with a reason, audited), then
	// encrypted in the browser for the link.
	let sendAfterReveal = $state(false);
	// Downloading an item's file (sc-344): revealed with a reason, like a secret.
	let fileReveal = $state(false);
	let sending: { item: Item; text: string } | null = $state(null);
	let sendOpen = $state(false);
	// Asking the client for an item's new secret (sc-325): saving the answer
	// replaces it.
	let requesting: Item | null = $state(null);
	let requestOpen = $state(false);

	const KINDS = [
		{ value: 'login', label: 'Login' },
		{ value: 'api_key', label: 'API key' },
		{ value: 'wifi', label: 'Wi-Fi' },
		{ value: 'note', label: 'Secret note' },
		{ value: 'snmp', label: 'SNMP' },
		{ value: 'other', label: 'Other' }
	];
	const kindLabel = (k: string) => KINDS.find((x) => x.value === k)?.label ?? k;

	// SNMP credentials (ADR-158): settings shown, community or keys sealed.
	const SNMP_VERSIONS = [
		{ value: 'v2c', label: 'v2c (community)' },
		{ value: 'v3', label: 'v3 (user and keys)' }
	];
	const SNMP_LEVELS = [
		{ value: 'authPriv', label: 'Authentication and privacy' },
		{ value: 'authNoPriv', label: 'Authentication only' },
		{ value: 'noAuthNoPriv', label: 'Neither' }
	];
	const SNMP_AUTH = ['sha1', 'sha224', 'sha256', 'sha384', 'sha512'].map((v) => ({
		value: v,
		label: v.replace('sha', 'SHA-').replace('SHA-1', 'SHA-1')
	}));
	const SNMP_PRIV = ['aes128', 'aes192', 'aes256'].map((v) => ({
		value: v,
		label: v.replace('aes', 'AES-')
	}));
	const snmpSummary = (s: NonNullable<Item['snmp']>) =>
		s.version === 'v2c'
			? 'SNMP v2c'
			: [
					'SNMP v3',
					SNMP_LEVELS.find((l) => l.value === s.securityLevel)?.label,
					SNMP_AUTH.find((a) => a.value === s.authProtocol)?.label,
					SNMP_PRIV.find((a) => a.value === s.privProtocol)?.label
				]
					.filter(Boolean)
					.join(' · ');
	/** An SNMP item's revealed secret, for people. */
	const snmpShown = (secret: string) => {
		try {
			const s = JSON.parse(secret) as { community?: string; authKey?: string; privKey?: string };
			return [
				s.community && `Community: ${s.community}`,
				s.authKey && `Authentication key: ${s.authKey}`,
				s.privKey && `Privacy key: ${s.privKey}`
			]
				.filter(Boolean)
				.join('\n');
		} catch {
			return secret;
		}
	};
	let kind = $state('login');
	let snmpVersion = $state('v3');
	let snmpLevel = $state('authPriv');

	let editing: Item | null = $state(null);
	let open = $state(false);
	let errors: Record<string, string> = $state({});

	// The one secret on screen: hidden again after 30 seconds.
	let shown: { id: string; secret: string } | null = $state(null);
	let hideTimer: ReturnType<typeof setTimeout> | undefined;
	let revealing: Item | null = $state(null);
	let revealOpen = $state(false);
	let reason = $state('');

	function hide() {
		clearTimeout(hideTimer);
		shown = null;
	}

	/** Downloads an item's file: revealed (audited), then saved by the browser. */
	async function download(item: Item) {
		const res = await fetch(`/vault/${item.id}/file`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ reason })
		});
		const body = (await res.json()) as {
			name?: string;
			contentType?: string;
			data?: string;
			message?: string;
		};
		if (!res.ok || body.data === undefined) {
			toast.push({ title: body.message ?? 'Could not download it.', tone: 'danger' });
			return;
		}
		const bytes = Uint8Array.from(atob(body.data), (c) => c.charCodeAt(0));
		const url = URL.createObjectURL(
			new Blob([bytes], { type: body.contentType || 'application/octet-stream' })
		);
		const a = document.createElement('a');
		a.href = url;
		a.download = body.name ?? 'file';
		a.click();
		setTimeout(() => URL.revokeObjectURL(url), 1000);
	}

	async function reveal() {
		const item = revealing;
		if (!item) return;
		if (fileReveal) {
			fileReveal = false;
			revealOpen = false;
			revealing = null;
			await download(item);
			reason = '';
			return;
		}
		const res = await fetch(`/vault/${item.id}/reveal`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ reason })
		});
		const body = (await res.json()) as { secret?: string; message?: string };
		revealOpen = false;
		revealing = null;
		reason = '';
		if (!res.ok || body.secret === undefined) {
			toast.push({ title: body.message ?? 'Could not reveal it.', tone: 'danger' });
			return;
		}
		if (sendAfterReveal) {
			sendAfterReveal = false;
			const text = item.username ? `${item.username}\n${body.secret}` : body.secret;
			sending = { item, text };
			sendOpen = true;
			return;
		}
		clearTimeout(hideTimer);
		shown = { id: item.id, secret: item.kind === 'snmp' ? snmpShown(body.secret) : body.secret };
		hideTimer = setTimeout(hide, 30_000);
	}

	async function copy(text: string, what: string) {
		await navigator.clipboard.writeText(text);
		toast.push({ title: `${what} copied.`, tone: 'success' });
	}

	const done =
		(message: string): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				open = false;
				errors = {};
			} else if (result.type === 'failure') {
				const failed = (
					result.data as { vault?: { message?: string; errors?: Record<string, string> } }
				)?.vault;
				errors = failed?.errors ?? {};
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
	const isLink = (url: string) => /^https?:\/\//i.test(url);
	const size = (bytes: number) =>
		bytes < 1024
			? `${bytes} B`
			: bytes < 1024 * 1024
				? `${Math.round(bytes / 1024)} KB`
				: `${(bytes / 1024 / 1024).toFixed(1)} MB`;
	const when = (v: string) => new Date(v).toLocaleString();
</script>

<Card title="Passwords" description="Encrypted. Every reveal is recorded with who, when and why.">
	{#snippet actions()}
		{#if canManage}
			<Button
				onclick={() => {
					editing = null;
					errors = {};
					kind = 'login';
					snmpVersion = 'v3';
					snmpLevel = 'authPriv';
					open = true;
				}}
			>
				<Plus size={16} /> Add
			</Button>
		{/if}
	{/snippet}
	{#if items.length === 0}
		<EmptyState
			title="No passwords yet"
			description="Keep this client's admin logins, keys and Wi-Fi passwords here."
		>
			{#snippet icon()}<KeyRound size={20} />{/snippet}
		</EmptyState>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Passwords">
			{#each items as item (item.id)}
				<li class="flex flex-col gap-1.5 py-3 first:pt-0 last:pb-0">
					<div class="flex flex-wrap items-center justify-between gap-2">
						<div class="flex min-w-0 flex-wrap items-center gap-2">
							<span class="font-medium text-fg">{item.name}</span>
							<Badge>{kindLabel(item.kind)}</Badge>
							{#each item.tags as tag (tag)}<Badge tone="info">{tag}</Badge>{/each}
						</div>
						<div class="flex shrink-0 gap-2">
							{#if item.hasSecret}
								{#if shown?.id === item.id}
									<Button
										size="sm"
										variant="ghost"
										onclick={hide}
										aria-label="Hide the secret of {item.name}"
									>
										<EyeOff size={14} /> Hide
									</Button>
								{:else}
									<Button
										size="sm"
										onclick={() => {
											sendAfterReveal = false;
											fileReveal = false;
											revealing = item;
											revealOpen = true;
										}}
										aria-label="Reveal the secret of {item.name}"
									>
										<Eye size={14} /> Reveal
									</Button>
								{/if}
								{#if secretLinks}
									<Button
										size="sm"
										onclick={() => {
											sendAfterReveal = true;
											fileReveal = false;
											revealing = item;
											revealOpen = true;
										}}
										aria-label="Send {item.name} as a secret link"
									>
										<Send size={14} /> Send
									</Button>
								{/if}
							{/if}
							{#if item.fileName}
								<Button
									size="sm"
									onclick={() => {
										sendAfterReveal = false;
										fileReveal = true;
										revealing = item;
										revealOpen = true;
									}}
									aria-label="Download the file of {item.name}"
								>
									<Download size={14} /> File
								</Button>
							{/if}
							{#if canManage && secretLinks}
								<Button
									size="sm"
									onclick={() => {
										requesting = item;
										requestOpen = true;
									}}
									aria-label="Ask the client for {item.name}"
								>
									<LockKeyhole size={14} /> Request
								</Button>
							{/if}
							{#if canManage}
								<Button
									size="sm"
									variant="ghost"
									onclick={() => {
										editing = item;
										errors = {};
										kind = item.kind;
										snmpVersion = item.snmp?.version ?? 'v3';
										snmpLevel = item.snmp?.securityLevel ?? 'authPriv';
										open = true;
									}}
									aria-label="Edit {item.name}"
								>
									Edit
								</Button>
							{/if}
						</div>
					</div>
					<div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm text-fg-muted">
						{#if item.snmp}<span>{snmpSummary(item.snmp)}</span>{/if}
						{#if item.username}
							<span class="flex items-center gap-1">
								<span class="font-mono">{item.username}</span>
								<button
									type="button"
									class="hover:text-fg"
									aria-label="Copy the username of {item.name}"
									onclick={() => copy(item.username, 'Username')}
								>
									<Copy size={12} />
								</button>
							</span>
						{/if}
						{#if item.url}
							{#if isLink(item.url)}
								<!-- eslint-disable svelte/no-navigation-without-resolve -- an outside address -->
								<a
									class="underline hover:text-fg"
									href={item.url}
									target="_blank"
									rel="noopener noreferrer"
								>
									{item.url}
								</a>
								<!-- eslint-enable svelte/no-navigation-without-resolve -->
							{:else}
								<span class="font-mono">{item.url}</span>
							{/if}
						{/if}
					</div>
					{#if shown?.id === item.id}
						<div
							class="flex items-center gap-2 rounded-control bg-surface-sunken px-3 py-2"
							data-testid="vault-secret"
						>
							<code class="min-w-0 flex-1 font-mono text-sm break-all whitespace-pre-wrap text-fg">
								{shown.secret}
							</code>
							<Button size="sm" onclick={() => shown && copy(shown.secret, 'Secret')}>
								<Copy size={14} /> Copy
							</Button>
						</div>
					{/if}
					{#if item.fileName}
						<p class="flex items-center gap-1.5 text-sm text-fg-muted">
							<Paperclip size={14} />
							<span class="font-medium text-fg">{item.fileName}</span>
							{#if item.fileSize != null}<span>({size(item.fileSize)})</span>{/if}
						</p>
					{/if}
					{#if item.notes}<p class="text-sm whitespace-pre-wrap text-fg">{item.notes}</p>{/if}
					<p class="text-xs text-fg-subtle">
						{item.lastRevealedAt ? `Last revealed ${when(item.lastRevealedAt)}` : 'Never revealed'}
						{#if item.secretChangedAt}
							· secret set {when(item.secretChangedAt)}{/if}
					</p>
				</li>
			{/each}
		</ul>
	{/if}
</Card>

<Dialog
	bind:open={revealOpen}
	title={fileReveal
		? `Download File: ${revealing?.name ?? ''}`
		: `${sendAfterReveal ? 'Send' : 'Reveal'} ${revealing?.name ?? ''}`}
>
	<form
		class="flex flex-col gap-4"
		onsubmit={(e) => {
			e.preventDefault();
			void reveal();
		}}
	>
		<p class="text-sm text-fg-muted">
			{sendAfterReveal
				? 'It’s revealed to your browser, which encrypts it for a one-time link. The reveal is recorded with your name and the reason.'
				: 'The reveal is recorded with your name and the reason.'}
		</p>
		<Field label="Reason" for="vault-reason" hint="Optional, e.g. the ticket you're working">
			<Input id="vault-reason" bind:value={reason} maxlength={500} autocomplete="off" />
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (revealOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">
				{sendAfterReveal ? 'Next' : fileReveal ? 'Download' : 'Reveal'}
			</Button>
		</div>
	</form>
</Dialog>

<Dialog bind:open title={editing ? `Edit ${editing.name}` : 'Add a Password'}>
	<form
		method="POST"
		action="?tab=vault&/vaultSave"
		enctype="multipart/form-data"
		use:enhance={done(editing ? 'Saved.' : 'Added.')}
		class="flex flex-col gap-4"
		autocomplete="off"
	>
		{#if editing}
			<input type="hidden" name="itemId" value={editing.id} />
			<input type="hidden" name="version" value={editing.version} />
		{/if}
		<input type="hidden" name="tab" value="vault" />
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Name" for="vault-name" error={errors.name}>
				<Input id="vault-name" name="name" required maxlength={200} value={editing?.name ?? ''} />
			</Field>
			<Field label="Kind" for="vault-kind" error={errors.kind}>
				<Select id="vault-kind" name="kind" options={KINDS} bind:value={kind} />
			</Field>
			<Field
				label={kind === 'snmp' ? 'SNMPv3 User' : 'Username'}
				for="vault-username"
				hint={kind === 'snmp' && snmpVersion === 'v2c' ? 'Not used by v2c' : undefined}
				error={errors.username}
			>
				<Input
					id="vault-username"
					name="username"
					maxlength={500}
					value={editing?.username ?? ''}
					autocomplete="off"
				/>
			</Field>
			<Field label="Address" for="vault-url" hint="A URL, host or IP" error={errors.url}>
				<Input id="vault-url" name="url" maxlength={2000} value={editing?.url ?? ''} />
			</Field>
			{#if kind === 'snmp'}
				<Field label="SNMP Version" for="vault-snmp-version" error={errors['snmp/version']}>
					<Select
						id="vault-snmp-version"
						name="snmpVersion"
						options={SNMP_VERSIONS}
						bind:value={snmpVersion}
					/>
				</Field>
				{#if snmpVersion === 'v2c'}
					<Field
						label="Community"
						for="vault-snmp-community"
						hint={editing?.hasSecret
							? 'Leave empty to keep the current one'
							: 'Stored encrypted. Never public or private unless the device really uses it'}
						error={errors['snmp/community'] ?? errors.secret}
					>
						<Input
							id="vault-snmp-community"
							name="snmpCommunity"
							type="password"
							autocomplete="new-password"
						/>
					</Field>
				{:else}
					<Field label="Security Level" for="vault-snmp-level" error={errors['snmp/securityLevel']}>
						<Select
							id="vault-snmp-level"
							name="snmpLevel"
							options={SNMP_LEVELS}
							bind:value={snmpLevel}
						/>
					</Field>
					<Field
						label="Context"
						for="vault-snmp-context"
						hint="Optional"
						error={errors['snmp/context']}
					>
						<Input
							id="vault-snmp-context"
							name="snmpContext"
							maxlength={32}
							value={editing?.snmp?.context ?? ''}
						/>
					</Field>
					{#if snmpLevel !== 'noAuthNoPriv'}
						<Field label="Authentication" for="vault-snmp-auth" error={errors['snmp/authProtocol']}>
							<Select
								id="vault-snmp-auth"
								name="snmpAuthProtocol"
								options={SNMP_AUTH}
								value={editing?.snmp?.authProtocol ?? 'sha256'}
							/>
						</Field>
						<Field
							label="Authentication Key"
							for="vault-snmp-auth-key"
							hint={editing?.hasSecret
								? 'Leave both keys empty to keep them'
								: 'At least 8 characters, stored encrypted'}
							error={errors['snmp/authKey']}
						>
							<Input
								id="vault-snmp-auth-key"
								name="snmpAuthKey"
								type="password"
								autocomplete="new-password"
							/>
						</Field>
					{/if}
					{#if snmpLevel === 'authPriv'}
						<Field label="Privacy" for="vault-snmp-priv" error={errors['snmp/privProtocol']}>
							<Select
								id="vault-snmp-priv"
								name="snmpPrivProtocol"
								options={SNMP_PRIV}
								value={editing?.snmp?.privProtocol ?? 'aes128'}
							/>
						</Field>
						<Field
							label="Privacy Key"
							for="vault-snmp-priv-key"
							hint="At least 8 characters, stored encrypted"
							error={errors['snmp/privKey']}
						>
							<Input
								id="vault-snmp-priv-key"
								name="snmpPrivKey"
								type="password"
								autocomplete="new-password"
							/>
						</Field>
					{/if}
				{/if}
			{:else}
				<Field
					label="Secret"
					for="vault-secret"
					class="sm:col-span-2"
					hint={editing?.hasSecret
						? 'Leave empty to keep the current secret'
						: 'The password, key or secret note: stored encrypted'}
					error={errors.secret}
				>
					<Input id="vault-secret" name="secret" type="password" autocomplete="new-password" />
				</Field>
			{/if}
			{#if editing?.hasSecret}
				<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
					<input type="checkbox" name="clearSecret" /> Remove the secret
				</label>
			{/if}
			<Field
				label="File"
				for="vault-file"
				class="sm:col-span-2"
				hint={editing?.fileName
					? `Replaces ${editing.fileName}. At most 10 MiB, stored encrypted`
					: 'Optional: a key file, certificate or recovery codes. At most 10 MiB, stored encrypted'}
				error={errors.file}
			>
				<input id="vault-file" name="file" type="file" class="text-sm text-fg" />
			</Field>
			{#if editing?.fileName}
				<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
					<input type="checkbox" name="clearFile" /> Remove the file ({editing.fileName})
				</label>
			{/if}
			<Field
				label="Notes"
				for="vault-notes"
				class="sm:col-span-2"
				hint="Not secret: how to use it, who owns it"
				error={errors.notes}
			>
				<textarea
					id="vault-notes"
					name="notes"
					rows="3"
					maxlength="10000"
					class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
					>{editing?.notes ?? ''}</textarea
				>
			</Field>
			<Field
				label="Tags"
				for="vault-tags"
				hint="Separated by commas"
				error={errors.tags}
				class="sm:col-span-2"
			>
				<Input id="vault-tags" name="tags" value={editing?.tags.join(', ') ?? ''} />
			</Field>
		</div>
		<div class="flex justify-between gap-2">
			<div>
				{#if editing}
					<Button type="submit" variant="danger" formaction="?tab=vault&/vaultDelete">
						Delete
					</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>

{#if secretLinks && requesting}
	<SecretRequestDialog
		bind:open={requestOpen}
		settings={secretLinks}
		orgId={requesting.orgId}
		vaultItem={{ id: requesting.id, name: requesting.name }}
		initialLabel={requesting.name}
	/>
{/if}

{#if secretLinks && sending}
	<SecretLinkDialog
		bind:open={sendOpen}
		settings={secretLinks}
		{orgId}
		vaultItemId={sending.item.id}
		initialText={sending.text}
		initialLabel={sending.item.name}
	/>
{/if}
