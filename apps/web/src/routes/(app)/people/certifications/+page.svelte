<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, Input, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	type Cert = (typeof data.certifications)[number];
	let certOpen = $state(false);
	let cert: Cert | null = $state(null);
	let errors: Record<string, string> = $derived(form?.errors ?? {});

	const done =
		(message: string, after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Certifications" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Certifications
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Vendor certifications your people hold. Expiry is announced 30 days ahead and when it
				lapses.
			</p>
		</div>
		<div class="ml-auto">
			<Button
				variant="primary"
				onclick={() => {
					cert = null;
					certOpen = true;
				}}
			>
				<Plus size={16} /> New Certification
			</Button>
		</div>
	</div>

	<Card>
		{#if data.certifications.length === 0}
			<p class="text-sm text-fg-muted">No certifications yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.certifications as c (c.id)}
					<li class="flex items-center justify-between gap-3 py-2 first:pt-0">
						<div class="min-w-0">
							<p class="text-sm text-fg">
								{c.vendor}
								{c.name}
								{#if c.code}<span class="text-fg-muted">({c.code})</span>{/if}
							</p>
							<p class="text-xs text-fg-muted">
								{c.holders} holding it · {c.validityMonths
									? `valid ${c.validityMonths} months`
									: 'doesn’t expire'}
							</p>
						</div>
						<div class="flex gap-2">
							<Button
								size="sm"
								onclick={() => {
									cert = c;
									certOpen = true;
								}}
							>
								Edit
							</Button>
							<form
								method="POST"
								action="?/archiveCertification"
								use:enhance={done('Certification archived.')}
							>
								<input type="hidden" name="id" value={c.id} />
								<Button size="sm" type="submit" variant="ghost">Archive</Button>
							</form>
						</div>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog bind:open={certOpen} title={cert ? `Edit ${cert.name}` : 'New Certification'}>
	<form
		method="POST"
		action="?/certification"
		class="flex flex-col gap-4"
		use:enhance={done('Certification saved.', () => (certOpen = false))}
	>
		{#if cert}
			<input type="hidden" name="id" value={cert.id} />
			<input type="hidden" name="version" value={cert.version} />
		{/if}
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Vendor" for="cert-vendor" error={errors.vendor}>
				<Input
					id="cert-vendor"
					name="vendor"
					required
					value={cert?.vendor ?? ''}
					placeholder="Microsoft"
				/>
			</Field>
			<Field label="Code" for="cert-code" error={errors.code}>
				<Input id="cert-code" name="code" value={cert?.code ?? ''} placeholder="AZ-104" />
			</Field>
		</div>
		<Field label="Name" for="cert-name" error={errors.name}>
			<Input
				id="cert-name"
				name="name"
				required
				value={cert?.name ?? ''}
				placeholder="Azure Administrator"
			/>
		</Field>
		<Field
			label="Valid for (months)"
			for="cert-validity"
			error={errors.validityMonths}
			hint="Empty: it doesn’t expire."
		>
			<Input
				id="cert-validity"
				name="validityMonths"
				type="number"
				min={1}
				max={240}
				value={cert?.validityMonths ? String(cert.validityMonths) : ''}
			/>
		</Field>
		<Field label="Description" for="cert-description">
			<Input id="cert-description" name="description" value={cert?.description ?? ''} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (certOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>
