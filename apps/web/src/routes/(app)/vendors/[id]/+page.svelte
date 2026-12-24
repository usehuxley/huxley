<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Globe, Mail, Phone } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		CurrencySelect,
		EmptyState,
		Field,
		Input,
		Select,
		Tabs
	} from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		VENDOR_CRITICALITY,
		VENDOR_DOCUMENT_KINDS,
		criticalityTone,
		label
	} from '#lib/compliance/labels.ts';
	import { PO_STATUSES, money, poRef, poTone } from '#lib/inventory/purchasing.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let v = $derived(data.vendor);
	let a = $derived(data.assessment);
	// The tab from the address, at first; then wherever you go.
	const initialTab = () => data.tab;
	let tab = $state(initialTab());
	type Tone = 'success' | 'warning' | 'danger' | 'info' | 'neutral';
	const tone = (t: string | null | undefined): Tone =>
		t === 'success' || t === 'warning' || t === 'danger' || t === 'info' ? t : 'neutral';
	const poLabel = (s: string) => PO_STATUSES.find((x) => x.value === s)?.label ?? s;
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<PageTitle title={`${v.name} · Vendors`} />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/vendors')} class="text-sm text-fg-muted hover:text-fg">Vendors</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{v.name}</h1>
		<p class="mt-2 flex flex-wrap items-center gap-x-5 gap-y-1 text-sm text-fg-muted">
			{#if !v.active}<Badge>Off</Badge>{/if}
			{#if v.criticality}
				<Badge tone={criticalityTone(v.criticality)}>
					{label(VENDOR_CRITICALITY, v.criticality)} risk
				</Badge>
			{/if}
			{#if v.website}
				<span class="flex items-center gap-1.5"><Globe size={14} /> {v.website}</span>
			{/if}
			{#if v.email}
				<span class="flex items-center gap-1.5"><Mail size={14} /> {v.email}</span>
			{/if}
			{#if v.phone}
				<span class="flex items-center gap-1.5"><Phone size={14} /> {v.phone}</span>
			{/if}
		</p>
	</div>

	<Tabs
		bind:value={tab}
		label="Vendor sections"
		items={[
			{ value: 'overview', label: 'Overview' },
			...(data.seeOrders
				? [{ value: 'orders', label: `Purchase Orders (${data.orders.length})` }]
				: []),
			...(data.seeProducts
				? [{ value: 'products', label: `Products (${data.products.length})` }]
				: []),
			{ value: 'clients', label: `Clients (${data.clients.length})` },
			...(data.seeRisk ? [{ value: 'risk', label: `Risk (${data.assessments.length})` }] : [])
		]}
	>
		{#snippet panel(value)}
			{#if value === 'overview'}
				<Card title="Contact and Commercial Details">
					<form
						method="POST"
						action="?/save"
						class="grid gap-4 sm:grid-cols-2"
						use:enhance={toasted()}
					>
						<fieldset class="contents" disabled={!data.canManage}>
							<Field label="Name" for="vendor-name" class="sm:col-span-2">
								<Input id="vendor-name" name="name" required maxlength={200} value={v.name} />
							</Field>
							<Field label="Orders email" for="vendor-email">
								<Input id="vendor-email" name="email" type="email" value={v.email ?? ''} />
							</Field>
							<Field label="Phone" for="vendor-phone">
								<Input id="vendor-phone" name="phone" value={v.phone ?? ''} />
							</Field>
							<Field label="Website" for="vendor-website">
								<Input id="vendor-website" name="website" value={v.website ?? ''} />
							</Field>
							<Field label="Your account number" for="vendor-account">
								<Input id="vendor-account" name="accountNumber" value={v.accountNumber ?? ''} />
							</Field>
							<Field label="Payment terms" for="vendor-terms">
								<Input
									id="vendor-terms"
									name="paymentTerms"
									placeholder="e.g. Net 30"
									value={v.paymentTerms ?? ''}
								/>
							</Field>
							<Field label="Currency" for="vendor-currency">
								<CurrencySelect
									id="vendor-currency"
									name="currency"
									value={v.currency}
									preferred={data.defaultCurrency}
								/>
							</Field>
							<Field label="Address" for="vendor-address" class="sm:col-span-2">
								<textarea id="vendor-address" name="address" rows="2" maxlength={1000} class={box}
									>{v.address ?? ''}</textarea
								>
							</Field>
							<Field label="Notes" for="vendor-notes" class="sm:col-span-2">
								<textarea id="vendor-notes" name="notes" rows="3" maxlength={4000} class={box}
									>{v.notes ?? ''}</textarea
								>
							</Field>
							<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
								<input type="checkbox" name="active" checked={v.active} /> In use
							</label>
						</fieldset>
						{#if data.canManage}
							<div class="sm:col-span-2"><Button type="submit">Save</Button></div>
						{/if}
					</form>
				</Card>
				{#if data.canManage}
					<form
						method="POST"
						action="?/remove"
						class="mt-4"
						use:enhance={toasted()}
						onsubmit={(e) => {
							if (!confirm(`Remove ${v.name} from the directory?`)) e.preventDefault();
						}}
					>
						<Button type="submit" variant="ghost">Remove Vendor</Button>
						<p class="mt-1 text-xs text-fg-subtle">
							Only a vendor without purchase orders or risk assessments can be removed; turn others
							off instead.
						</p>
					</form>
				{/if}
			{:else if value === 'orders'}
				<Card>
					{#if data.orders.length === 0}
						<EmptyState title="No purchase orders" description="Orders to this vendor show here." />
					{:else}
						<ul class="divide-y divide-border" aria-label="Purchase orders">
							{#each data.orders as o (o.id)}
								<li class="flex flex-wrap items-center gap-3 py-2.5">
									<a
										href={resolve('/(app)/purchasing/[id]', { id: o.id })}
										class="flex-1 text-sm font-medium text-fg hover:underline"
									>
										{poRef(o.number)}{#if o.vendorReference}
											<span class="text-xs text-fg-subtle">
												· their ref {o.vendorReference}
											</span>{/if}
									</a>
									<span class="font-mono text-sm text-fg-muted tabular-nums">
										{o.total === undefined ? '—' : money(o.total, o.currency)}
									</span>
									<Badge tone={poTone(o.status)}>{poLabel(o.status)}</Badge>
								</li>
							{/each}
						</ul>
					{/if}
					{#if data.canOrder}
						<p class="mt-3 text-sm">
							<a href={resolve('/(app)/purchasing')} class="text-accent hover:underline">
								New Purchase Order
							</a>
						</p>
					{/if}
				</Card>
			{:else if value === 'products'}
				<Card title="Catalog Products" description="Catalog products bought from this vendor.">
					{#if data.products.length === 0}
						<EmptyState
							title="No Products"
							description="Catalog products with this vendor show here."
						/>
					{:else}
						<ul class="divide-y divide-border" aria-label="Catalog products">
							{#each data.products as p (p.id)}
								<li class="flex flex-wrap items-center gap-3 py-2.5">
									<div class="min-w-0 flex-1">
										<a
											href="{resolve('/(app)/catalog')}?q={encodeURIComponent(p.sku)}"
											class="text-sm font-medium text-fg hover:underline"
										>
											{p.name}
										</a>
										<p class="text-xs text-fg-muted">
											<span class="font-mono">{p.sku}</span>{#if p.org}
												· {p.org}{/if}
										</p>
									</div>
									{#if !p.active}<Badge>Retired</Badge>{/if}
									{#if p.cost !== null}
										<span class="text-xs text-fg-muted tabular-nums">
											cost {money(p.cost, p.currency)}
										</span>
									{/if}
									<span class="font-mono text-sm text-fg-muted tabular-nums">
										{p.price === null ? '—' : money(p.price, p.currency)}
									</span>
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'clients'}
				<Card title="Clients Using It" description="Clients that depend on this vendor.">
					{#if data.clients.length === 0}
						<p class="text-sm text-fg-muted">No clients are marked as using it.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="Clients using it">
							{#each data.clients as c (c.orgId)}
								<li class="flex flex-wrap items-center gap-3 py-2">
									<a
										href={resolve('/(app)/clients/[id]', { id: c.orgId })}
										class="flex-1 text-sm font-medium text-fg hover:underline"
									>
										{c.orgName}
									</a>
									{#if c.orders}<Badge tone="info">
											{c.orders}
											{c.orders === 1 ? 'order' : 'orders'}
										</Badge>{/if}
									{#if c.products}<Badge tone="info">
											{c.products}
											{c.products === 1 ? 'product' : 'products'}
										</Badge>{/if}
									{#if c.assessmentId && data.seeRisk}
										<a
											href="{resolve('/(app)/vendors/[id]', { id: v.id })}?tab=risk&org={c.orgId}"
											class="text-sm text-accent hover:underline"
										>
											Vendor Risk
										</a>
									{/if}
									{#if data.canManage && !c.assessmentId && !c.orders && !c.products}
										<form method="POST" action="?/removeClient" use:enhance={toasted()}>
											<input type="hidden" name="orgId" value={c.orgId} />
											<Button
												type="submit"
												variant="ghost"
												size="sm"
												aria-label="Remove {c.orgName}"
											>
												Remove
											</Button>
										</form>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
					{#if data.canManage && data.addable.length > 0}
						<form
							method="POST"
							action="?/addClient"
							class="mt-3 flex flex-wrap items-end gap-2 border-t border-border pt-3"
							use:enhance={toasted()}
						>
							<Field label="Client" for="add-client">
								<Select id="add-client" name="orgId" options={data.addable} />
							</Field>
							<Button type="submit">Mark as Using It</Button>
						</form>
					{/if}
				</Card>
			{:else if value === 'risk'}
				{#if data.assessments.length > 0}
					<nav class="flex flex-wrap gap-2" aria-label="Assessments">
						{#each data.assessments as x (x.id)}
							<a
								href="{resolve('/(app)/vendors/[id]', { id: v.id })}?tab=risk&org={x.orgId}"
								aria-current={x.id === a?.id ? 'page' : undefined}
								class="rounded-control border px-3 py-1.5 text-sm {x.id === a?.id
									? 'border-accent text-fg'
									: 'border-border text-fg-muted hover:text-fg'}"
							>
								{x.orgName}
							</a>
						{/each}
					</nav>
				{/if}

				{#if a}
					<div class="mt-4 flex flex-col gap-4">
						<div class="flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
							<span>{a.orgName} · next review {a.nextReviewOn}</span>
							<Badge tone={criticalityTone(a.criticality)}>
								{label(VENDOR_CRITICALITY, a.criticality)}
							</Badge>
							{#if a.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
							{#if a.status === 'offboarded'}<Badge>Offboarded</Badge>{/if}
							{#if data.canAssess}
								<form method="POST" action="?/review" class="ml-auto" use:enhance={toasted()}>
									<input type="hidden" name="assessmentId" value={a.id} />
									<Button type="submit">Mark Reviewed</Button>
								</form>
							{/if}
						</div>

						<Card
							title="Documents"
							description="Reports, certificates and agreements, with when each runs out."
						>
							{#if data.documents.length === 0}
								<EmptyState
									title="No documents"
									description="Keep the vendor's SOC 2 report, insurance certificate or DPA here."
								/>
							{:else}
								<ul class="divide-y divide-border" aria-label="Documents">
									{#each data.documents as d (d.id)}
										<li class="flex flex-wrap items-center gap-3 py-2">
											<div class="min-w-0 flex-1">
												<a
													href={resolve('/(app)/vendors/documents/[id]/file', { id: d.id })}
													class="text-sm font-medium text-fg hover:underline"
												>
													{d.title}
												</a>
												<p class="text-xs text-fg-subtle">
													{label(VENDOR_DOCUMENT_KINDS, d.kind)}{#if d.validUntil}
														· valid until {d.validUntil}{/if}{#if d.uploadedByName}
														· {d.uploadedByName}{/if}
												</p>
											</div>
											{#if d.expired}<Badge tone="danger">Expired</Badge>{/if}
											{#if data.canAssess}
												<form method="POST" action="?/removeDocument" use:enhance={toasted()}>
													<input type="hidden" name="documentId" value={d.id} />
													<Button type="submit" variant="ghost" size="sm">Remove</Button>
												</form>
											{/if}
										</li>
									{/each}
								</ul>
							{/if}
							{#if data.canAssess}
								<form
									method="POST"
									action="?/upload"
									enctype="multipart/form-data"
									class="mt-3 grid gap-3 border-t border-border pt-3 sm:grid-cols-2"
									use:enhance={toasted()}
								>
									<input type="hidden" name="assessmentId" value={a.id} />
									<Field label="Title" for="doc-title">
										<Input id="doc-title" name="title" maxlength={300} />
									</Field>
									<Field label="Kind" for="doc-kind">
										<Select id="doc-kind" name="kind" options={[...VENDOR_DOCUMENT_KINDS]} />
									</Field>
									<Field label="Valid until" for="doc-valid">
										<Input id="doc-valid" name="validUntil" type="date" />
									</Field>
									<Field label="File" for="doc-file">
										<input id="doc-file" name="file" type="file" required class="text-sm text-fg" />
									</Field>
									<div class="sm:col-span-2"><Button type="submit">Keep It</Button></div>
								</form>
							{/if}
						</Card>

						<Card title="Risks" description="Risks about this vendor in the register.">
							{#if data.risks.length === 0}
								<p class="text-sm text-fg-muted">None recorded.</p>
							{:else}
								<ul class="divide-y divide-border" aria-label="Vendor risks">
									{#each data.risks as r (r.id)}
										<li class="flex items-center gap-3 py-2">
											<a
												href={resolve('/(app)/compliance/risks/[id]', { id: r.id })}
												class="flex-1 text-sm text-fg hover:underline"
											>
												{r.title}
											</a>
											<Badge tone={tone(r.current.tone)}>
												{r.current.band ?? 'Score'} · {r.current.value}
											</Badge>
										</li>
									{/each}
								</ul>
							{/if}
							{#if data.canAssess}
								<p class="mt-2 text-sm">
									<a
										href="{resolve('/(app)/compliance/risks')}?vendor={a.id}&org={a.orgId}"
										class="text-accent hover:underline"
									>
										Add a Risk About {v.name}
									</a>
								</p>
							{/if}
						</Card>

						<Card title="Assessment">
							{#key a.id}
								<form
									method="POST"
									action="?/saveRisk"
									class="grid gap-3 sm:grid-cols-2"
									use:enhance={toasted()}
								>
									<input type="hidden" name="assessmentId" value={a.id} />
									<input type="hidden" name="orgId" value={a.orgId} />
									<fieldset class="contents" disabled={!data.canAssess}>
										<Field label="Criticality" for="a-criticality">
											<Select
												id="a-criticality"
												name="criticality"
												value={a.criticality}
												options={[...VENDOR_CRITICALITY]}
											/>
										</Field>
										<Field label="What they provide" for="a-service">
											<Input
												id="a-service"
												name="service"
												maxlength={500}
												value={a.service ?? ''}
											/>
										</Field>
										<Field label="Owner" for="a-owner">
											<Select
												id="a-owner"
												name="ownerId"
												value={a.ownerId ?? ''}
												options={[
													{ value: '', label: 'Nobody' },
													...(a.ownerId && a.ownerId !== data.me
														? [{ value: a.ownerId, label: a.ownerName ?? 'Current owner' }]
														: []),
													{ value: data.me, label: 'Me' }
												]}
											/>
										</Field>
										<Field label="Review every (days)" for="a-interval">
											<Input
												id="a-interval"
												name="reviewIntervalDays"
												type="number"
												min="30"
												max="1095"
												value={String(a.reviewIntervalDays)}
											/>
										</Field>
										<Field label="Data they handle" for="a-data" class="sm:col-span-2">
											<textarea id="a-data" name="dataHandled" rows="2" maxlength={2000} class={box}
												>{a.dataHandled ?? ''}</textarea
											>
										</Field>
										<Field label="Notes" for="a-notes" class="sm:col-span-2">
											<textarea id="a-notes" name="notes" rows="3" maxlength={10000} class={box}
												>{a.notes ?? ''}</textarea
											>
										</Field>
										<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
											<input
												type="checkbox"
												name="offboarded"
												checked={a.status === 'offboarded'}
											/> Offboarded (no longer used)
										</label>
									</fieldset>
									{#if data.canAssess}
										<div class="sm:col-span-2"><Button type="submit">Save</Button></div>
									{/if}
								</form>
							{/key}
						</Card>
					</div>
				{:else}
					<EmptyState
						title="No risk assessments"
						description="Add one for your MSP or a client that depends on this vendor: how critical it is, the data it handles, and its reports and certificates."
					/>
				{/if}

				{#if data.canAssess && data.assessable.length > 0}
					<Card title="Add an Assessment" class="mt-4">
						<form
							method="POST"
							action="?/assess"
							class="grid gap-3 sm:grid-cols-2"
							use:enhance={toasted()}
						>
							<Field label="Whose vendor" for="assess-org" class="sm:col-span-2">
								<Select id="assess-org" name="orgId" options={data.assessable} />
							</Field>
							<Field label="Criticality" for="assess-criticality">
								<Select
									id="assess-criticality"
									name="criticality"
									value="medium"
									options={[...VENDOR_CRITICALITY]}
								/>
							</Field>
							<Field label="What they provide" for="assess-service">
								<Input
									id="assess-service"
									name="service"
									maxlength={500}
									placeholder="Offsite backup"
								/>
							</Field>
							<div class="sm:col-span-2"><Button type="submit">Add It</Button></div>
						</form>
					</Card>
				{/if}
			{/if}
		{/snippet}
	</Tabs>
</div>
