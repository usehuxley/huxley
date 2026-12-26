<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { Button, Card, Field, Input, Select, Switch } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let s = $derived(data.settings);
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
</Card>
