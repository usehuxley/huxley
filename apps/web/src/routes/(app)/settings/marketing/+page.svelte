<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { toasted } from '#lib/compliance/enhance.ts';
	import EmailSettingsForm from '#lib/email/EmailSettingsForm.svelte';
	import type { EmailFormResult } from '#lib/email/form.ts';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Card, Field, Input, Select, Switch, type BadgeTone } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	type DnsCheck = components['schemas']['MarketingDnsCheck'];
	type DnsRecord = components['schemas']['MarketingDnsRecord'];
	type PlusStatus = components['schemas']['MarketingPlusCheckStatus'];

	let { data, form }: PageProps = $props();
	let s = $derived(data.settings);
	let mailerResult = $derived(
		form && 'mailer' in form ? (form.mailer as EmailFormResult) : undefined
	);
	let dns = $derived(
		form && 'dns' in form
			? (form.dns as { selector: string; check?: DnsCheck; error?: string })
			: undefined
	);
	let checking = $state(false);

	// The plus-addressing check (sc-376): refreshed while it waits.
	let plus = $derived(data.plusCheck);
	let plusError = $derived(
		form && 'plus' in form ? (form.plus as { error?: string }).error : undefined
	);
	let probing = $state(false);
	const plusTones: Record<PlusStatus, BadgeTone> = {
		waiting: 'neutral',
		passed: 'success',
		failed: 'danger'
	};
	const plusLabels: Record<PlusStatus, string> = {
		waiting: 'Waiting',
		passed: 'Works',
		failed: 'Failed'
	};
	$effect(() => {
		if (plus?.status !== 'waiting') return;
		const timer = setInterval(() => void invalidateAll(), 10_000);
		return () => clearInterval(timer);
	});

	const tones: Record<DnsRecord['status'], BadgeTone> = {
		ok: 'success',
		warning: 'warning',
		missing: 'danger',
		error: 'danger'
	};
	const labels: Record<DnsRecord['status'], string> = {
		ok: 'Set up',
		warning: 'Check',
		missing: 'Missing',
		error: 'Problem'
	};
	let rows = $derived(
		dns?.check
			? ([
					['SPF', dns.check.spf],
					['DKIM', dns.check.dkim],
					['DMARC', dns.check.dmarc]
				] as [string, DnsRecord | null | undefined][])
			: []
	);
</script>

<PageTitle title="Marketing · Settings" />

<Card
	title="Marketing"
	description="Who campaign email may go to, how fast it goes out, and what it counts."
>
	<form method="POST" action="?/save" class="grid gap-4 md:grid-cols-2" use:enhance={toasted()}>
		<input type="hidden" name="version" value={s.version} />
		<Field
			label="Consent"
			for="consentMode"
			hint="Opt-out suits email to existing clients; opt-in only emails contacts who said yes."
		>
			<Select
				id="consentMode"
				name="consentMode"
				value={s.consentMode}
				options={[
					{ value: 'opt_out', label: 'Email everyone who hasn’t opted out' },
					{ value: 'opt_in', label: 'Email only contacts who opted in' }
				]}
			/>
		</Field>
		<Field
			label="Emails a minute"
			for="sendRate"
			hint="At most this many campaign emails a minute."
		>
			<Input id="sendRate" name="sendRate" type="number" min="1" max="6000" value={s.sendRate} />
		</Field>
		<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
			<Switch name="trackOpens" checked={s.trackOpens} />
			Count opens (a tracking image in each email)
		</label>
		<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
			<Switch name="trackClicks" checked={s.trackClicks} />
			Count clicks (links go through Huxley first)
		</label>
		<p class="-mt-2 text-xs text-fg-muted md:col-span-2">
			Both are off by default. Only the first open and the first click of each recipient are kept.
		</p>
		<Field
			label="Footer"
			for="footer"
			hint="At the end of every campaign email, e.g. your company’s postal address (anti-spam laws ask for one)."
			class="md:col-span-2"
		>
			<textarea
				id="footer"
				name="footer"
				rows={3}
				maxlength={1000}
				class="rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg"
				>{s.footer}</textarea
			>
		</Field>
		<h3 class="text-sm font-semibold text-fg md:col-span-2">Sender</h3>
		<p class="-mt-2 text-xs text-fg-muted md:col-span-2">
			Campaign email comes from the system email address unless you set one here. Set up SPF and
			DKIM for its domain first, or receiving servers may mark it as spam.
			<a class="underline" href="https://docs.usehuxley.io/marketing#sender">How to set it up</a>
		</p>
		<Field label="From Name" for="fromName" hint="e.g. Acme News.">
			<Input id="fromName" name="fromName" maxlength={100} value={s.fromName ?? ''} />
		</Field>
		<Field
			label="From Address"
			for="fromAddress"
			hint="On the system email’s domain, a mailbox’s domain, or a sending domain below."
		>
			<Input
				id="fromAddress"
				name="fromAddress"
				type="email"
				maxlength={320}
				value={s.fromAddress ?? ''}
			/>
		</Field>
		<Field label="Reply-To" for="replyTo" hint="Where replies go. Empty: the From address.">
			<Input id="replyTo" name="replyTo" type="email" maxlength={320} value={s.replyTo ?? ''} />
		</Field>
		<Field
			label="Sending Domains"
			for="senderDomains"
			hint="More domains the From address may use, separated by commas, once their SPF and DKIM are set up."
		>
			<Input id="senderDomains" name="senderDomains" value={s.senderDomains.join(', ')} />
		</Field>
		<Field
			label="Bounce Mailbox"
			for="bounceMailboxId"
			hint="Bounce reports go to this mailbox, and Huxley reads them: an address that bounces for good is suppressed. Set a mailbox’s purpose to Bounce reports to list it here."
			class="md:col-span-2"
		>
			<Select
				id="bounceMailboxId"
				name="bounceMailboxId"
				value={s.bounceMailboxId ?? ''}
				options={[{ value: '', label: 'None' }, ...data.bounceMailboxes]}
			/>
		</Field>
		<div class="md:col-span-2"><Button type="submit" variant="primary">Save</Button></div>
	</form>

	<section
		class="mt-6 flex flex-col gap-3 border-t border-border pt-4"
		aria-labelledby="dns-check-title"
	>
		<h3 id="dns-check-title" class="text-sm font-semibold text-fg">Check DNS</h3>
		<p class="-mt-2 text-xs text-fg-muted">
			Looks up the SPF, DKIM and DMARC records of the saved From address’s domain and says what’s
			missing. Save the sender first.
		</p>
		<form
			method="POST"
			action="?/dns"
			class="flex flex-wrap items-end gap-3"
			use:enhance={() => {
				checking = true;
				return async ({ update }) => {
					await update({ reset: false });
					checking = false;
				};
			}}
		>
			<Field
				label="DKIM Selector"
				for="dkimSelector"
				hint="From your mail provider, e.g. selector1. Leave blank to skip DKIM."
			>
				<Input
					id="dkimSelector"
					name="dkimSelector"
					maxlength={100}
					autocomplete="off"
					value={dns?.selector ?? ''}
				/>
			</Field>
			<Button type="submit" disabled={checking}>{checking ? 'Checking…' : 'Check DNS'}</Button>
		</form>
		{#if dns?.error}
			<p role="alert" class="text-sm text-danger">{dns.error}</p>
		{:else if dns?.check}
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="DNS records">
				{#each rows as [label, record] (label)}
					<li class="flex flex-col gap-1 py-2">
						<div class="flex items-center gap-2">
							<span class="w-14 font-medium text-fg">{label}</span>
							{#if record}
								<Badge tone={tones[record.status]}>{labels[record.status]}</Badge>
								<code class="text-xs text-fg-muted">{record.name}</code>
							{:else}
								<span class="text-xs text-fg-muted">Not checked: no selector.</span>
							{/if}
						</div>
						{#if record}
							{#each record.found as found (found)}
								<code class="ml-16 block text-xs break-all text-fg">{found}</code>
							{/each}
							{#if record.lookups != null}
								<p class="ml-16 text-xs text-fg-muted" data-testid="spf-lookups">
									{record.lookups > 10 ? 'More than 10' : record.lookups} of 10 DNS lookups.
								</p>
							{/if}
							{#if record.followed.length}
								<details class="ml-16 text-xs text-fg-muted">
									<summary class="cursor-pointer">
										Includes ({record.followed.length})
									</summary>
									<ul class="mt-1 flex flex-col gap-1">
										{#each record.followed as followed, i (i)}
											<li><code class="break-all text-fg">{followed}</code></li>
										{/each}
									</ul>
								</details>
							{/if}
							{#if record.keyType}
								<p class="ml-16 text-xs text-fg-muted" data-testid="dkim-key">
									{record.keyType === 'ed25519'
										? 'Ed25519 key.'
										: record.keyBits
											? `${record.keyBits}-bit RSA key.`
											: 'RSA key.'}
								</p>
							{/if}
							{#if record.advice}
								<p class="ml-16 text-xs text-fg-muted">{record.advice}</p>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</section>

	<section
		class="mt-6 flex flex-col gap-3 border-t border-border pt-4"
		aria-labelledby="plus-check-title"
	>
		<h3 id="plus-check-title" class="text-sm font-semibold text-fg">Check Plus Addressing</h3>
		<p class="-mt-2 text-xs text-fg-muted">
			Bounce reports for each campaign email go to the bounce mailbox’s address with a code after a
			+, such as bounces+3f9c…@yourmsp.com, so the mailbox must take plus addresses. This sends a
			test message to such an address and watches the bounce mailbox for it. Save the bounce mailbox
			first.
		</p>
		<form
			method="POST"
			action="?/plusCheck"
			use:enhance={() => {
				probing = true;
				return async ({ update }) => {
					await update({ reset: false });
					probing = false;
				};
			}}
		>
			<Button type="submit" disabled={probing || !s.bounceMailboxId}>
				{probing ? 'Sending…' : 'Check Plus Addressing'}
			</Button>
		</form>
		{#if plusError}
			<p role="alert" class="text-sm text-danger">{plusError}</p>
		{/if}
		{#if plus}
			<div class="flex flex-col gap-1 text-sm" data-testid="plus-check">
				<div class="flex flex-wrap items-center gap-2">
					<Badge tone={plusTones[plus.status]}>{plusLabels[plus.status]}</Badge>
					<code class="text-xs break-all text-fg-muted">{plus.address}</code>
					<span class="text-xs text-fg-muted">
						Sent {new Date(plus.sentAt).toLocaleString()}
					</span>
				</div>
				<p class="text-xs text-fg-muted" role={plus.status === 'failed' ? 'alert' : undefined}>
					{plus.advice}
				</p>
			</div>
		{/if}
	</section>
</Card>

{#if data.mailer}
	<Card
		title="Marketing Mailer"
		description="An SMTP server or Microsoft 365 account just for marketing email: campaign email and sign-up confirmations. Bulk sends then don’t affect the reputation of the system email. Without one, marketing email goes through the system email (Settings → Email)."
	>
		<div class="flex max-w-2xl flex-col gap-4">
			{#if data.mailer.configured}
				<p class="text-sm text-fg-muted" data-testid="marketing-mailer-status">
					Marketing email goes through this account.{#if data.mailer.updatedAt}
						Last changed {new Date(data.mailer.updatedAt).toLocaleString()}.{/if}
				</p>
			{:else}
				<p class="text-sm text-fg-muted" data-testid="marketing-mailer-status">
					Not set up: marketing email goes through the system email.
				</p>
			{/if}
			<EmailSettingsForm
				saved={data.mailer.configured ? data.mailer : null}
				result={mailerResult}
				testTo={data.email}
				saveAction="?/mailerSave"
				saveLabel="Save Mailer"
				testAction="?/mailerTest"
			>
				{#snippet before()}
					{#if data.mailer?.configured}
						<Button type="submit" variant="danger" formaction="?/mailerRemove" formnovalidate>
							Remove
						</Button>
					{/if}
				{/snippet}
			</EmailSettingsForm>
		</div>
	</Card>
{/if}
