<!--
	The template a record kind's PDFs use at each provider organization
	(sc-253 invoices, sc-254 quotes), or at one client (its page, sc-285):
	which one it is and where it's chosen, Customize (a published copy,
	chosen here, opened in the designer), Edit, Choose Another and Reset.
	Templates are reports (ADR-133). The actions show where the person may
	manage reports at that organization.
-->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { FileText, Pencil, Wand2 } from '@lucide/svelte';
	import { Badge, Button, Card, Field, Select, toast } from '@usehuxley/ui';
	import type { RecordPdf } from '#lib/server/recordPdf.ts';

	let { pdf }: { pdf: RecordPdf } = $props();

	let noun = $derived(pdf.label.toLowerCase());
	let picked = $state<Record<string, string>>({});

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'redirect') return;
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
</script>

{#each pdf.orgs as o (o.orgId)}
	<Card
		title={pdf.orgs.length > 1 ? `${pdf.label} PDF: ${o.name}` : `${pdf.label} PDF`}
		description={pdf.client
			? `How ${o.name}’s ${noun} PDFs look: downloads, the portal and emailed ${noun}s. Customize it to give ${o.name} a template of its own.`
			: `How ${noun} PDFs look: downloads, the portal and emailed ${noun}s. Clients below use it unless they have their own.`}
	>
		<section class="flex flex-col gap-4" aria-label="{pdf.label} PDF template">
			<div class="flex flex-wrap items-center gap-3">
				<FileText size={18} class="text-fg-subtle" />
				<p class="text-sm text-fg">
					Uses
					<span class="font-semibold">
						{o.chosen ? o.chosen.reportName : `the built-in ${pdf.label}`}
					</span>
				</p>
				{#if !o.chosen}
					<Badge tone="neutral">Built in</Badge>
				{:else if o.here}
					<Badge tone="success">Customized</Badge>
				{:else}
					<Badge tone="neutral">From {o.from ?? 'above'}</Badge>
				{/if}
			</div>

			{#if o.canManage}
				<div class="flex flex-wrap items-center gap-2">
					{#if o.chosen && o.here}
						<Button
							variant="primary"
							size="sm"
							href={resolve('/(app)/reports/[id]', { id: o.chosen.reportId })}
						>
							<Pencil size={15} /> Edit Template
						</Button>
					{:else}
						<form method="POST" action="?/customizePdf" use:enhance={said}>
							<input type="hidden" name="record" value={pdf.record} />
							<input type="hidden" name="orgId" value={o.orgId} />
							<Button type="submit" variant="primary" size="sm">
								<Wand2 size={15} /> Customize
							</Button>
						</form>
					{/if}
					{#if o.here}
						<form method="POST" action="?/resetPdf" use:enhance={said}>
							<input type="hidden" name="record" value={pdf.record} />
							<input type="hidden" name="orgId" value={o.orgId} />
							<Button type="submit" variant="secondary" size="sm">Reset to Default</Button>
						</form>
					{/if}
				</div>
				<p class="text-[13px] text-fg-muted">
					{#if o.chosen && o.here}
						Edit it in the designer and publish: {noun} PDFs use the published version.
					{:else}
						Customize makes an editable copy of this template, uses it here and opens it in the
						designer. Nothing changes until you publish an edit.
					{/if}
				</p>
				{#if o.options.length}
					<form
						method="POST"
						action="?/choosePdf"
						use:enhance={said}
						class="flex max-w-xl flex-wrap items-end gap-2"
					>
						<input type="hidden" name="record" value={pdf.record} />
						<input type="hidden" name="orgId" value={o.orgId} />
						<div class="min-w-64 flex-1">
							<Field label="Use Another Template" for="pdf-{pdf.record}-{o.orgId}">
								<Select
									id="pdf-{pdf.record}-{o.orgId}"
									name="reportId"
									value={picked[o.orgId] ?? ''}
									options={[{ value: '', label: 'Pick a published template' }, ...o.options]}
									onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
										(picked[o.orgId] = e.currentTarget.value)}
								/>
							</Field>
						</div>
						<Button type="submit" variant="secondary" size="sm" disabled={!picked[o.orgId]}>
							Use It
						</Button>
					</form>
				{/if}
			{:else}
				<p class="text-[13px] text-fg-muted">Changing it needs permission to manage reports.</p>
			{/if}
		</section>
	</Card>
{/each}
