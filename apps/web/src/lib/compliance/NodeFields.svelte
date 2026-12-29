<script lang="ts">
	// The access map's node attributes (ADR-160), for adding and editing.
	import { Field, Input, Select } from '@usehuxley/ui';
	import {
		AUTH_MECHANISMS,
		CLASSIFICATIONS,
		CRITICALITIES,
		MFAS,
		NODE_KINDS,
		PRIVILEGES,
		STORAGES,
		TENANCIES,
		withBlank,
		type AccessNode
	} from './access.ts';

	type Option = { value: string; label: string };
	let {
		node,
		prefix = 'node',
		me,
		vendors = [],
		full = true
	}: {
		node?: AccessNode;
		/** Keeps ids unique when two forms are on one page. */
		prefix?: string;
		me: string;
		vendors?: Option[];
		/** All attributes, or only the main ones (adding). */
		full?: boolean;
	} = $props();
	const id = (k: string) => `${prefix}-${k}`;
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<Field label="Kind" for={id('kind')}>
	<Select id={id('kind')} name="kind" value={node?.kind ?? 'connection'} options={NODE_KINDS} />
</Field>
<Field label="Name" for={id('name')}>
	<Input
		id={id('name')}
		name="name"
		required
		maxlength={200}
		value={node?.name ?? ''}
		placeholder="Partner Center app"
	/>
</Field>
<Field label="Auth Mechanism" for={id('auth')}>
	<Select
		id={id('auth')}
		name="authMechanism"
		value={node?.authMechanism ?? ''}
		options={withBlank(AUTH_MECHANISMS)}
	/>
</Field>
<Field label="Privilege" for={id('privilege')}>
	<Select
		id={id('privilege')}
		name="privilege"
		value={node?.privilege ?? ''}
		options={withBlank(PRIVILEGES)}
	/>
</Field>
<Field label="Tenancy Boundary" for={id('tenancy')}>
	<Select
		id={id('tenancy')}
		name="tenancy"
		value={node?.tenancy ?? ''}
		options={withBlank(TENANCIES)}
	/>
</Field>
<Field label="Credential Storage" for={id('storage')}>
	<Select
		id={id('storage')}
		name="credentialStorage"
		value={node?.credentialStorage ?? ''}
		options={withBlank(STORAGES)}
	/>
</Field>
<Field label="MFA / Conditional Access" for={id('mfa')}>
	<Select id={id('mfa')} name="mfa" value={node?.mfa ?? ''} options={withBlank(MFAS)} />
</Field>
<Field label="Data Classification Reached" for={id('classification')}>
	<Select
		id={id('classification')}
		name="dataClassification"
		value={node?.dataClassification ?? ''}
		options={withBlank(CLASSIFICATIONS)}
	/>
</Field>
<Field label="Criticality" for={id('criticality')}>
	<Select
		id={id('criticality')}
		name="criticality"
		value={node?.criticality ?? ''}
		options={withBlank(CRITICALITIES)}
	/>
</Field>
<div class="flex flex-col justify-end gap-2 pb-1 text-sm text-fg">
	<label class="flex items-center gap-2">
		<input type="checkbox" name="adminConsent" checked={node?.adminConsent ?? false} /> Admin consent
		for the whole tenant
	</label>
	<label class="flex items-center gap-2">
		<input type="checkbox" name="internetExposed" checked={node?.internetExposed ?? false} /> Exposed
		to the internet
	</label>
</div>
<Field
	label="Granted Scopes"
	for={id('granted')}
	class="sm:col-span-2"
	hint="One a line, as the provider names them (Mail.Read, Directory.ReadWrite.All)."
>
	<textarea id={id('granted')} name="grantedScopes" rows="3" class={textarea}
		>{(node?.grantedScopes ?? []).join('\n')}</textarea
	>
</Field>
{#if full}
	<Field
		label="Used Scopes"
		for={id('used')}
		class="sm:col-span-2"
		hint="What it's actually seen using. Granted scopes not here count as over-privilege. Leave empty when not known."
	>
		<textarea id={id('used')} name="usedScopes" rows="2" class={textarea}
			>{(node?.usedScopes ?? []).join('\n')}</textarea
		>
	</Field>
	<Field label="Credential Lifetime (Days)" for={id('lifetime')}>
		<Input
			id={id('lifetime')}
			name="credentialLifetimeDays"
			type="number"
			min={0}
			max={36500}
			value={node?.credentialLifetimeDays ?? ''}
		/>
	</Field>
	<Field label="Rotate Every (Days)" for={id('rotation')}>
		<Input
			id={id('rotation')}
			name="rotationDays"
			type="number"
			min={1}
			max={3650}
			value={node?.rotationDays ?? ''}
		/>
	</Field>
	<Field label="Last Rotated" for={id('rotated')}>
		<Input id={id('rotated')} name="lastRotatedOn" type="date" value={node?.lastRotatedOn ?? ''} />
	</Field>
	<Field label="Credential Expires" for={id('expires')}>
		<Input
			id={id('expires')}
			name="credentialExpiresOn"
			type="date"
			value={node?.credentialExpiresOn ?? ''}
		/>
	</Field>
	<Field label="Owner" for={id('owner')}>
		<Select
			id={id('owner')}
			name="ownerId"
			value={node?.ownerId ?? ''}
			options={[
				{ value: '', label: 'Nobody' },
				...(node?.ownerId && node.ownerId !== me
					? [{ value: node.ownerId, label: node.ownerName ?? 'Current owner' }]
					: []),
				{ value: me, label: 'Me' }
			]}
		/>
	</Field>
	{#if vendors.length > 0 || node?.vendorId}
		<Field label="Vendor" for={id('vendor')}>
			<Select
				id={id('vendor')}
				name="vendorId"
				value={node?.vendorId ?? ''}
				options={[
					{ value: '', label: 'None' },
					...(node?.vendorId && !vendors.some((v) => v.value === node.vendorId)
						? [{ value: node.vendorId, label: 'Current vendor' }]
						: []),
					...vendors
				]}
			/>
		</Field>
	{/if}
	<Field label="Status" for={id('status')}>
		<Select
			id={id('status')}
			name="status"
			value={node?.status ?? 'active'}
			options={[
				{ value: 'active', label: 'Active' },
				{ value: 'disabled', label: 'Disabled (left out of the analysis)' }
			]}
		/>
	</Field>
	{#if node?.assetId}<input type="hidden" name="assetId" value={node.assetId} />{/if}
	<Field label="Description" for={id('description')} class="sm:col-span-2">
		<Input
			id={id('description')}
			name="description"
			maxlength={2000}
			value={node?.description ?? ''}
		/>
	</Field>
	<Field label="Notes" for={id('notes')} class="sm:col-span-2">
		<textarea id={id('notes')} name="notes" rows="3" maxlength={10000} class={textarea}
			>{node?.notes ?? ''}</textarea
		>
	</Field>
{/if}
