<script lang="ts">
	// What an identity provider (Entra ID, Google Workspace) says about an
	// access map node (ADR-161): shown, not scored. Credentials are names
	// and dates only; Huxley never reads their values.
	import { Badge, Card, Table, Th, TableView } from '@usehuxley/ui';
	import { providerFacts, type ProviderFacts } from './access.ts';

	let {
		details,
		today,
		lastSignIn
	}: {
		details: Record<string, unknown>;
		today: string;
		/** A user's last sign-in (the node's last use); `undefined` for others. */
		lastSignIn?: string | null;
	} = $props();
	let f: ProviderFacts = $derived(providerFacts(details));
	const dateTime = (v: string | null) =>
		v
			? new Date(v).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
			: 'Never';

	const credentialView = new TableView(() => f.credentials, {
		kind: (c) => c.kind,
		name: (c) => c.name,
		on: (c) => c.on,
		starts: (c) => c.startsOn,
		expires: (c) => c.expiresOn
	});
</script>

<Card
	title={f.provider === 'entra' ? 'From Entra ID' : 'From Google Workspace'}
	description="Read by the last sync. Credentials show their names and dates only."
>
	<dl class="grid gap-x-6 gap-y-1.5 text-sm sm:grid-cols-[12rem_1fr]" aria-label="Provider details">
		{#each f.facts as [label, value] (label)}
			<dt class="text-fg-subtle">{label}</dt>
			<dd class="break-all text-fg">{value}</dd>
		{/each}
		{#if lastSignIn !== undefined}
			<dt class="text-fg-subtle">Last sign-in</dt>
			<dd>{lastSignIn ? dateTime(lastSignIn) : 'Not known'}</dd>
		{/if}
		{#if f.userSignIns}
			<dt class="text-fg-subtle">Last interactive sign-in</dt>
			<dd>{dateTime(f.userSignIns.interactive)}</dd>
			<dt class="text-fg-subtle">Last non-interactive sign-in</dt>
			<dd>{dateTime(f.userSignIns.nonInteractive)}</dd>
		{/if}
		{#if f.signIns}
			<dt class="text-fg-subtle">Last sign-in</dt>
			<dd>{dateTime(f.signIns.last)}</dd>
			<dt class="text-fg-subtle">Last delegated sign-in</dt>
			<dd>{dateTime(f.signIns.delegated)}</dd>
			<dt class="text-fg-subtle">Last app-only sign-in</dt>
			<dd>{dateTime(f.signIns.appOnly)}</dd>
		{/if}
	</dl>

	{#if f.permissions.length > 0}
		<h3 class="mt-4 mb-1.5 text-xs font-semibold tracking-wide text-fg-muted uppercase">
			Permissions
		</h3>
		<ul class="flex flex-wrap gap-1.5" aria-label="Permissions">
			{#each f.permissions as p (p.kind + p.name)}
				<li><Badge tone={p.kind === 'application' ? 'warning' : 'neutral'}>{p.name}</Badge></li>
			{/each}
		</ul>
		<p class="mt-1 text-xs text-fg-subtle">
			Amber: application permissions, used with no user signed in.
		</p>
	{/if}

	{#if f.owners.length > 0}
		<h3 class="mt-4 mb-1.5 text-xs font-semibold tracking-wide text-fg-muted uppercase">Owners</h3>
		<ul class="text-sm" aria-label="Owners">
			{#each f.owners as o, i (i)}
				<li>
					{o.name ?? 'Unnamed'}{#if o.principal}<span class="text-fg-subtle">
							· {o.principal}
						</span>{/if}
				</li>
			{/each}
		</ul>
	{/if}

	{#if f.provider === 'entra' && f.app}
		<h3 class="mt-4 mb-1.5 text-xs font-semibold tracking-wide text-fg-muted uppercase">
			Credentials
		</h3>
		{#if f.credentials.length === 0}
			<p class="text-sm text-fg-subtle">No secrets or certificates.</p>
		{:else}
			<Table view={credentialView} noun="credentials" card={false} aria-label="Credentials">
				<thead>
					<tr>
						<Th sort="kind">Kind</Th>
						<Th sort="name">Name</Th>
						<Th sort="on">On</Th>
						<Th sort="starts">Starts</Th>
						<Th sort="expires">Expires</Th>
					</tr>
				</thead>
				<tbody class="divide-y divide-border">
					{#each credentialView.shown as c, i (i)}
						<tr>
							<td>{c.kind === 'secret' ? 'Secret' : 'Certificate'}</td>
							<td>{c.name ?? '—'}</td>
							<td class="text-fg-muted">
								{c.on === 'app_registration' ? 'App registration' : 'Enterprise app'}
							</td>
							<td class="tabular-nums">{c.startsOn ?? '—'}</td>
							<td class="tabular-nums">
								{c.expiresOn ?? '—'}
								{#if c.expiresOn && c.expiresOn < today}
									<Badge tone="danger">Expired</Badge>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</Table>
		{/if}
	{/if}
</Card>
