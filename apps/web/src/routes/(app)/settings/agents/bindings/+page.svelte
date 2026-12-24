<script lang="ts">
	/**
	 * Secret bindings (sc-229) for an organization's devices and its
	 * clients': which vault item fills each bound script secret there.
	 */
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Card } from '@usehuxley/ui';
	import SecretBindings from '#lib/agents/SecretBindings.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<PageTitle title="Secret Bindings · Huxley Agent · Settings" />

<div class="flex flex-col gap-6">
	<header>
		<h2 class="text-xl font-semibold text-fg">Secret Bindings</h2>
		<p class="mt-1 text-sm text-fg-muted">
			A script version can bind a secret per client. Each client's devices then get the vault item
			that client's binding names, and check the binding's approvals themselves. Adding a client is
			one binding, not a new version.
			<a class="font-semibold text-accent hover:underline" href={resolve('/(app)/settings/agents')}>
				Back to Huxley Agent
			</a>
		</p>
	</header>
	<form method="GET" class="flex max-w-md flex-col gap-1 text-[13px] font-semibold text-fg-muted">
		<label for="bindings-org">Organization</label>
		<select
			id="bindings-org"
			name="orgId"
			class="rounded-control border border-border-strong bg-surface px-2 py-1.5 font-normal text-fg"
			value={data.orgId}
			onchange={(e) => e.currentTarget.form?.requestSubmit()}
		>
			{#each data.orgs as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
		</select>
		<span class="font-normal text-fg-subtle">Shows its bindings and its clients'.</span>
	</form>
	<Card title="Bindings">
		<SecretBindings
			bindings={data.bindings}
			scripts={data.scripts}
			orgs={data.bindOrgs}
			vaultItems={data.vaultItems}
			providerOrgId={data.providerOrgId}
			canApprove={data.canApprove}
			myApproverId={data.myApproverId}
			showScript
		/>
	</Card>
</div>
