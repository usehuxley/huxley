<script lang="ts">
	import { enhance } from '#lib/enhance.ts';
	import { Button } from '@usehuxley/ui';

	/** The built-in packs a module relies on, and whether they're set up. */
	let {
		module,
		packs,
		canInstall,
		message = null
	}: {
		module: string;
		packs: { key: string; name: string; active: boolean }[];
		canInstall: boolean;
		message?: string | null;
	} = $props();

	const what: Record<string, string> = {
		'huxley/invoice-review':
			'Invoices submitted for review wait, because nothing sends them to reviewers.',
		'huxley/expense-approval':
			'Submitted expense reports wait, because nothing sends them to be approved.',
		'huxley/receipt-reading': 'Receipts added to expenses aren’t read by AI.',
		'huxley/quote-review':
			'Quotes submitted for review wait, because nothing sends them to reviewers.',
		'huxley/sales-notifications':
			'Nobody is told about sales tasks they’re given, or when clients answer their quotes.',
		'huxley/storefront':
			'Nobody is told about storefront requests, and client approvers aren’t emailed.',
		'huxley/servicedesk-escalations':
			'Nobody is told about escalation requests, or when they’re approved or declined.',
		'huxley/secret-links': 'Nobody is told when a client sends a secret you asked for.',
		'huxley/signing': 'Nobody is told when an envelope is signed, declined or expires.',
		'huxley/billing-credit-hold':
			'Nobody is told when a client goes on credit hold or comes off it.',
		// sc-363: the packs sc-333 moved code into.
		'huxley/purchase-approvals':
			'Purchase orders submitted over the approval threshold wait, because nothing sends them to be approved.',
		'huxley/inventory-stock-alerts': 'Nobody is told when stock falls to its reorder point.',
		'huxley/workforce-approvals':
			'Nobody is told about submitted timesheets or time off requests, or when they’re decided.',
		'huxley/certification-reminders': 'Nobody is reminded when a certification is about to expire.',
		'huxley/dev-git': 'Stories don’t move to done when their pull request is merged.',
		'huxley/agent-inventory':
			'Huxley Agent devices don’t update their assets, and new devices don’t get one.',
		'huxley/asset-warranties': 'Nobody is told when an asset’s warranty is about to end.',
		'huxley/network-discovery':
			'Nobody is told when network discovery finds new devices waiting for review.',
		'huxley/sales-fulfilment':
			'Accepted quotes don’t become sales orders, because nothing makes them.',
		'huxley/marketing-bounces':
			'Bounce reports aren’t read, so addresses that bounce keep getting campaign email.',
		'huxley/client-health':
			'Client health isn’t scored, and nobody is told when a client is declining.',
		'huxley/compliance-requests':
			'Clients aren’t emailed when you ask them for evidence, a sign-off, a risk acceptance or a policy attestation.',
		// sc-374
		'huxley/contract-renewals':
			'Nobody is reminded when an agreement is due to renew, or told when it renews.',
		'huxley/project-budget-alerts':
			'Project managers aren’t told when a project reaches a budget threshold or a milestone.',
		'huxley/knowledge-reviews':
			'Nobody is told when an article is submitted for review, or when it’s sent back.'
	};
	let missing = $derived(packs.filter((p) => !p.active));
</script>

{#if message}
	<p class="text-sm text-fg" role="status">{message}</p>
{/if}
{#each missing as pack (pack.key)}
	<div
		class="flex flex-wrap items-center justify-between gap-3 rounded-control bg-warning-soft p-3 text-sm text-warning"
		role="alert"
		aria-label="{pack.name} isn't set up"
	>
		<p>
			<span class="font-medium">{pack.name} isn’t set up.</span>
			{what[pack.key] ?? ''}
			{#if !canInstall}Ask someone who can install packs to install it.{/if}
		</p>
		{#if canInstall}
			<form method="POST" action="?/installModulePack" use:enhance>
				<input type="hidden" name="module" value={module} />
				<input type="hidden" name="key" value={pack.key} />
				<Button type="submit" size="sm" aria-label="Install {pack.name}">Install</Button>
			</form>
		{/if}
	</div>
{/each}
