<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import {
		VENDOR_CRITICALITY,
		VENDOR_DOCUMENT_KINDS,
		criticalityTone,
		label
	} from '#lib/compliance/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let v = $derived(data.vendor);
	type Tone = 'success' | 'warning' | 'danger' | 'info' | 'neutral';
	const tone = (t: string | null | undefined): Tone =>
		t === 'success' || t === 'warning' || t === 'danger' || t === 'info' ? t : 'neutral';
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<svelte:head>
	<title>{v.name} · Vendor risk · Huxley</title>
</svelte:head>

<div class="flex max-w-5xl flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/compliance/vendors')} class="text-sm text-fg-muted hover:text-fg">
				Vendors
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{v.name}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>{v.orgName} · next review {v.nextReviewOn}</span>
				<Badge tone={criticalityTone(v.criticality)}>
					{label(VENDOR_CRITICALITY, v.criticality)}
				</Badge>
				{#if v.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
				{#if v.status === 'offboarded'}<Badge>Offboarded</Badge>{/if}
			</p>
		</div>
		{#if data.canManage}
			<form method="POST" action="?/review" class="ml-auto" use:enhance={toasted()}>
				<Button type="submit">Mark reviewed</Button>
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
								href={resolve('/(app)/compliance/vendor-documents/[id]/file', { id: d.id })}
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
						{#if data.canManage}
							<form method="POST" action="?/removeDocument" use:enhance={toasted()}>
								<input type="hidden" name="documentId" value={d.id} />
								<Button type="submit" variant="ghost" size="sm">Remove</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if data.canManage}
			<form
				method="POST"
				action="?/upload"
				enctype="multipart/form-data"
				class="mt-3 grid gap-3 border-t border-border pt-3 sm:grid-cols-2"
				use:enhance={toasted()}
			>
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
				<div class="sm:col-span-2"><Button type="submit">Keep it</Button></div>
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
		{#if data.canManage}
			<p class="mt-2 text-sm">
				<a
					href="{resolve('/(app)/compliance/risks')}?vendor={v.id}&org={v.orgId}"
					class="text-accent hover:underline"
				>
					Add a risk about {v.name}
				</a>
			</p>
		{/if}
	</Card>

	<Card title="Details">
		<form method="POST" action="?/save" class="grid gap-3 sm:grid-cols-2" use:enhance={toasted()}>
			<input type="hidden" name="orgId" value={v.orgId} />
			<fieldset class="contents" disabled={!data.canManage}>
				<Field label="Name" for="v-name">
					<Input id="v-name" name="name" required maxlength={200} value={v.name} />
				</Field>
				<Field label="Criticality" for="v-criticality">
					<Select
						id="v-criticality"
						name="criticality"
						value={v.criticality}
						options={[...VENDOR_CRITICALITY]}
					/>
				</Field>
				<Field label="What they provide" for="v-service">
					<Input id="v-service" name="service" maxlength={500} value={v.service ?? ''} />
				</Field>
				<Field label="Website" for="v-website">
					<Input id="v-website" name="website" type="url" maxlength={500} value={v.website ?? ''} />
				</Field>
				<Field label="Owner" for="v-owner">
					<Select
						id="v-owner"
						name="ownerId"
						value={v.ownerId ?? ''}
						options={[
							{ value: '', label: 'Nobody' },
							...(v.ownerId && v.ownerId !== data.me
								? [{ value: v.ownerId, label: v.ownerName ?? 'Current owner' }]
								: []),
							{ value: data.me, label: 'Me' }
						]}
					/>
				</Field>
				<Field label="Review every (days)" for="v-interval">
					<Input
						id="v-interval"
						name="reviewIntervalDays"
						type="number"
						min="30"
						max="1095"
						value={String(v.reviewIntervalDays)}
					/>
				</Field>
				<Field label="Data they handle" for="v-data" class="sm:col-span-2">
					<textarea id="v-data" name="dataHandled" rows="2" maxlength={2000} class={box}
						>{v.dataHandled ?? ''}</textarea
					>
				</Field>
				<Field label="Notes" for="v-notes" class="sm:col-span-2">
					<textarea id="v-notes" name="notes" rows="3" maxlength={10000} class={box}
						>{v.notes ?? ''}</textarea
					>
				</Field>
				<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
					<input type="checkbox" name="offboarded" checked={v.status === 'offboarded'} /> Offboarded (no
					longer used)
				</label>
			</fieldset>
			{#if data.canManage}<div class="sm:col-span-2"><Button type="submit">Save</Button></div>{/if}
		</form>
	</Card>
</div>
