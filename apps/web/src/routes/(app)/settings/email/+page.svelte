<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { Card } from '@usehuxley/ui';
	import EmailSettingsForm from '#lib/email/EmailSettingsForm.svelte';
	import type { EmailFormResult } from '#lib/email/form.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let result = $derived(form && 'email' in form ? (form.email as EmailFormResult) : undefined);
	let s = $derived(data.settings);
</script>

<PageTitle title="Email · Settings" />

<Card
	title="Email"
	description="How Huxley sends its own email: password resets, invitations, notifications, reports and workflow emails. Service desk mailboxes send replies with their own settings."
>
	<div class="flex max-w-2xl flex-col gap-4">
		{#if s && !s.configured}
			<p role="alert" class="text-sm text-warning">
				Email isn't set up, so Huxley can't send password resets, invitations or notifications.
			</p>
		{:else if s && !s.enabled}
			<p role="alert" class="text-sm text-warning">
				Emails with links are off until the server's <code>auth.public_url</code> is set.
			</p>
		{/if}
		{#if s?.updatedAt}
			<p class="text-sm text-fg-muted">
				Last changed {new Date(s.updatedAt).toLocaleString()}.
			</p>
		{/if}
		<EmailSettingsForm
			saved={s}
			{result}
			testTo={data.email}
			saveAction="?/save"
			testAction="?/test"
		/>
	</div>
</Card>
